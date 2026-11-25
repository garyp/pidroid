//! [`FileKeyCipher`]: AES-256-GCM under a key kept in a file.
//!
//! Sealed layout: a 12-byte random nonce, then the ciphertext with its 16-byte tag.
//!
//! The key file `<keys>/secret.key` holds exactly 32 raw bytes (no encoding), mode 0600, in a
//! directory of mode 0700. It is the Linux cipher. On Android it is used as an interim (ruling
//! P6) until plan 1b brings a cipher whose key lives in the Android Keystore (spec §7.3).

use std::fs::{DirBuilder, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};

use super::{SecretCipher, SecretError};

/// The key file's name inside the keys directory.
pub const KEY_FILE: &str = "secret.key";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

pub struct FileKeyCipher {
    aead: Aes256Gcm,
}

impl FileKeyCipher {
    /// Opens `<keys_dir>/secret.key`, or creates the directory (0700) and a fresh random key
    /// (0600) if there is none. An empty key file (left by a crash before its write) is
    /// replaced. Any other length than 32 bytes is refused, never replaced: replacing it could
    /// lose every sealed secret.
    pub fn open_or_create(keys_dir: &Path) -> Result<Self, SecretError> {
        let io =
            |what: &Path, e: std::io::Error| SecretError::Io(format!("{}: {e}", what.display()));
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(keys_dir)
            .map_err(|e| io(keys_dir, e))?;
        let path = keys_dir.join(KEY_FILE);
        let mut key = [0u8; KEY_LEN];
        let mut replaced_empty = false;
        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(mut f) => {
                    getrandom::fill(&mut key)
                        .map_err(|e| SecretError::Cipher(format!("random: {e}")))?;
                    let written = f.write_all(&key).and_then(|()| f.sync_all());
                    if let Err(e) = written {
                        // Never leave a short key file behind: the next open would refuse it.
                        let _ = std::fs::remove_file(&path);
                        return Err(io(&path, e));
                    }
                    break;
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    let mut bytes = Vec::with_capacity(KEY_LEN + 1);
                    std::fs::File::open(&path)
                        .and_then(|f| f.take(KEY_LEN as u64 + 1).read_to_end(&mut bytes))
                        .map_err(|e| io(&path, e))?;
                    if bytes.is_empty() && !replaced_empty {
                        // A crash between creating and writing the file: nothing was ever
                        // sealed with it, so it is safe to replace.
                        std::fs::remove_file(&path).map_err(|e| io(&path, e))?;
                        replaced_empty = true;
                        continue;
                    }
                    if bytes.len() != KEY_LEN {
                        return Err(SecretError::Cipher(format!(
                            "{}: key file must be exactly {KEY_LEN} bytes",
                            path.display()
                        )));
                    }
                    key.copy_from_slice(&bytes);
                    bytes.fill(0);
                    break;
                }
                Err(e) => return Err(io(&path, e)),
            }
        }
        let aead = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key));
        key.fill(0);
        Ok(Self { aead })
    }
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

    fn open(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError> {
        if sealed.len() < NONCE_LEN + TAG_LEN {
            return Err(SecretError::Cipher("sealed value too short".into()));
        }
        let (nonce, ct) = sealed.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().expect("split at the nonce length");
        self.aead
            .decrypt(&Nonce::from(nonce), Payload { msg: ct, aad })
            .map_err(|_| SecretError::Cipher("cannot open sealed value (wrong key or name)".into()))
    }
}
