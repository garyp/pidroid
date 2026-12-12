//! [`FileKeyCipher`]: AES-256-GCM under a key kept in a file, wrapped by a [`KeyWrapper`].
//!
//! Sealed layout: a 12-byte random nonce, then the ciphertext with its 16-byte tag. There is
//! no per-entry version byte: the secrets file's `format` versions every entry.
//!
//! The key file `<keys>/secret.key` (mode 0600, in a directory of mode 0700) holds
//! `[KEY_FILE_FORMAT][wrapper kind][wrapped key]`. [`PlainKey`] (kind 0) stores the 32 raw
//! bytes, for Linux and tests; on Android the key is wrapped by a Keystore key (kind 1).
//!
//! Both are checked before use: `keys/` must be a real directory (its last component is
//! `lstat`ed; ancestors may be symlinks, as Android's `/data/user/0` is), and the key file is
//! opened with `O_NOFOLLOW`. Each must be owned by the effective uid with no group or other
//! permission bits. Anything else is refused, never repaired.

use std::fs::{DirBuilder, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use zeroize::Zeroizing;

use super::{SecretCipher, SecretError};

/// The key file's name inside the keys directory.
pub const KEY_FILE: &str = "secret.key";
/// The first byte of the key file: the only layout this build reads and writes.
pub const KEY_FILE_FORMAT: u8 = 1;
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
/// Longest key file read; a real one is far shorter.
const MAX_KEY_FILE: u64 = 4096;

/// Protects the data key at rest. `kind` is stored in the key file, so a file wrapped by one
/// kind is never handed to another.
pub trait KeyWrapper: Send + Sync {
    fn kind(&self) -> u8;
    fn wrap(&self, key: &[u8]) -> Result<Vec<u8>, SecretError>;
    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError>;
}

/// Kind 0: the key is stored as is. For Linux and tests.
pub struct PlainKey;

impl KeyWrapper for PlainKey {
    fn kind(&self) -> u8 {
        0
    }
    fn wrap(&self, key: &[u8]) -> Result<Vec<u8>, SecretError> {
        Ok(key.to_vec())
    }
    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        Ok(Zeroizing::new(wrapped.to_vec()))
    }
}

pub struct FileKeyCipher {
    aead: Aes256Gcm,
}

fn io(what: &Path, e: std::io::Error) -> SecretError {
    SecretError::Io(format!("{}: {e}", what.display()))
}

/// Refuses old or foreign data, pointing at the only remedy before release.
fn refuse_old_data(path: &Path, what: &str) -> SecretError {
    SecretError::Cipher(format!(
        "{}: {what}; there is no migration before release, so clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage) \
         and start again",
        path.display()
    ))
}

/// Refuses `meta` unless it is owned by the effective uid with no group or other bits.
fn check_private(path: &Path, meta: &Metadata) -> Result<(), SecretError> {
    let euid = rustix::process::geteuid().as_raw();
    if meta.uid() != euid || meta.mode() & 0o077 != 0 {
        return Err(SecretError::Cipher(format!(
            "{}: refused: must be owned by uid {euid} with no group or other access (uid {}, \
             mode {:o})",
            path.display(),
            meta.uid(),
            meta.mode() & 0o7777
        )));
    }
    Ok(())
}

/// Opens the private regular file at `path` for reading, never through a symlink. A missing
/// file is `Ok(None)`. `O_NONBLOCK` keeps a FIFO planted at `path` from blocking the open (it is
/// then refused as not a regular file); it changes nothing for a regular file.
pub(super) fn open_private(path: &Path) -> Result<Option<File>, SecretError> {
    let f = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(SecretError::Cipher(format!(
                "{}: refused: is a symlink",
                path.display()
            )))
        }
        Err(e) => return Err(io(path, e)),
    };
    let meta = f.metadata().map_err(|e| io(path, e))?;
    if !meta.is_file() {
        return Err(SecretError::Cipher(format!(
            "{}: refused: not a regular file",
            path.display()
        )));
    }
    check_private(path, &meta)?;
    Ok(Some(f))
}

/// Creates `keys_dir` (0700) if it is missing, then refuses it unless it is a real, private
/// directory.
fn check_keys_dir(keys_dir: &Path) -> Result<(), SecretError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(keys_dir)
        .map_err(|e| io(keys_dir, e))?;
    let meta = std::fs::symlink_metadata(keys_dir).map_err(|e| io(keys_dir, e))?;
    if !meta.is_dir() {
        return Err(SecretError::Cipher(format!(
            "{}: refused: not a directory (a symlink?)",
            keys_dir.display()
        )));
    }
    check_private(keys_dir, &meta)
}

impl FileKeyCipher {
    /// Opens `<keys_dir>/secret.key` with `wrapper`, or creates the directory (0700) and a
    /// fresh random key (0600) if there is none. An empty key file (left by a crash before its
    /// write) is replaced. Any other file this build cannot use is refused, never replaced:
    /// replacing it could lose every sealed secret.
    pub fn open_or_create(keys_dir: &Path, wrapper: &dyn KeyWrapper) -> Result<Self, SecretError> {
        check_keys_dir(keys_dir)?;
        let path = keys_dir.join(KEY_FILE);
        let mut replaced_empty = false;
        let key = loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            {
                Ok(f) => break create_key(&path, keys_dir, f, wrapper)?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    let Some(f) = open_private(&path)? else {
                        continue; // Removed in between: create it.
                    };
                    // Sized up front, so no reallocation leaves a copy of the key behind.
                    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_KEY_FILE as usize + 1));
                    f.take(MAX_KEY_FILE)
                        .read_to_end(&mut bytes)
                        .map_err(|e| io(&path, e))?;
                    if bytes.is_empty() && !replaced_empty {
                        // A crash between creating and writing the file: nothing was ever
                        // sealed with it, so it is safe to replace.
                        std::fs::remove_file(&path).map_err(|e| io(&path, e))?;
                        replaced_empty = true;
                        continue;
                    }
                    break read_key(&path, &bytes, wrapper)?;
                }
                Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                    return Err(SecretError::Cipher(format!(
                        "{}: refused: is a symlink",
                        path.display()
                    )))
                }
                Err(e) => return Err(io(&path, e)),
            }
        };
        let aead = Aes256Gcm::new_from_slice(&key)
            .map_err(|_| SecretError::Cipher("bad key length".into()))?;
        Ok(Self { aead })
    }
}

/// The key file's first two bytes (format and wrapper kind; never the key), read through
/// [`open_private`] like the key itself. `Ok(None)` when the file is missing or shorter.
#[cfg(target_os = "android")]
pub(crate) fn key_file_head(keys_dir: &Path) -> Result<Option<[u8; 2]>, SecretError> {
    let path = keys_dir.join(KEY_FILE);
    let Some(mut f) = open_private(&path)? else {
        return Ok(None);
    };
    let mut head = [0u8; 2];
    match f.read_exact(&mut head) {
        Ok(()) => Ok(Some(head)),
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(io(&path, e)),
    }
}

/// Fills the new, empty key file `f` with a fresh wrapped key and returns the key. On an
/// error the file is removed, so the next open does not find a short one.
fn create_key(
    path: &Path,
    keys_dir: &Path,
    mut f: File,
    wrapper: &dyn KeyWrapper,
) -> Result<Zeroizing<Vec<u8>>, SecretError> {
    let made = (|| {
        let mut key = Zeroizing::new(vec![0u8; KEY_LEN]);
        getrandom::fill(&mut key).map_err(|e| SecretError::Cipher(format!("random: {e}")))?;
        let wrapped = Zeroizing::new(wrapper.wrap(&key)?);
        let mut bytes = Zeroizing::new(Vec::with_capacity(2 + wrapped.len()));
        bytes.extend_from_slice(&[KEY_FILE_FORMAT, wrapper.kind()]);
        bytes.extend_from_slice(&wrapped);
        f.write_all(&bytes)
            .and_then(|()| f.sync_all())
            .map_err(|e| io(path, e))?;
        Ok(key)
    })();
    if made.is_err() {
        let _ = std::fs::remove_file(path);
        return made;
    }
    File::open(keys_dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| io(keys_dir, e))?;
    made
}

/// The key in the key file `bytes`, unwrapped by `wrapper`.
fn read_key(
    path: &Path,
    bytes: &[u8],
    wrapper: &dyn KeyWrapper,
) -> Result<Zeroizing<Vec<u8>>, SecretError> {
    let [format, kind, wrapped @ ..] = bytes else {
        return Err(refuse_old_data(path, "key file too short"));
    };
    if *format != KEY_FILE_FORMAT {
        return Err(refuse_old_data(
            path,
            &format!(
                "key file format {format} (or an older raw key), but this build reads only \
                 format {KEY_FILE_FORMAT}"
            ),
        ));
    }
    if *kind != wrapper.kind() {
        return Err(refuse_old_data(
            path,
            &format!(
                "key wrapped by kind {kind}, but this build uses kind {}",
                wrapper.kind()
            ),
        ));
    }
    let key = wrapper.unwrap(wrapped).map_err(|e| {
        SecretError::Cipher(format!("{}: cannot unwrap the key: {e}", path.display()))
    })?;
    if key.len() != KEY_LEN {
        return Err(refuse_old_data(
            path,
            &format!("key is {} bytes, not {KEY_LEN}", key.len()),
        ));
    }
    Ok(key)
}

impl SecretCipher for FileKeyCipher {
    fn seal(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| SecretError::Cipher(format!("random: {e}")))?;
        let ct = self
            .aead
            .encrypt(&Nonce::from(nonce), Payload { msg: plain, aad })
            .map_err(|_| SecretError::Cipher("seal failed".into()))?;
        let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    fn open(&self, sealed: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        if sealed.len() < NONCE_LEN + TAG_LEN {
            return Err(SecretError::Cipher("sealed value too short".into()));
        }
        let (nonce, ct) = sealed.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().expect("split at the nonce length");
        self.aead
            .decrypt(&Nonce::from(nonce), Payload { msg: ct, aad })
            .map(Zeroizing::new)
            .map_err(|_| SecretError::Cipher("cannot open sealed value (wrong key or name)".into()))
    }
}
