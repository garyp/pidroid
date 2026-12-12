//! The on-disk form of the secret store: one JSON file, replaced atomically on every change.
//!
//! ```text
//! {"format":3,"secrets":{"<name>":"<entry>"}}
//! ```
//!
//! Each entry is the standard base64 of a [`SecretCipher`](super::SecretCipher) seal; the store
//! decides what is sealed. Entries carry no version of their own: `format` versions them all.
//! This module only reads and writes the map. The file is read with `O_NOFOLLOW` and must be
//! a regular file owned by the effective uid with no group or other permission bits.

use std::collections::BTreeMap;
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::cipher::open_private;
use super::SecretError;

/// The only format this build reads and writes. Format 3 (plan 2g, C1, C20): each entry seals
/// `{binding, credential}`, a binding with one to three header slots and its auth method, and a
/// credential tagged by `kind`, under a key file of
/// [`KEY_FILE_FORMAT`](super::KEY_FILE_FORMAT) 1. Format 2 (one header per binding, a bare
/// value) is refused.
pub const FORMAT: u32 = 3;

#[derive(Serialize, Deserialize)]
struct SecretsFile {
    format: u32,
    secrets: BTreeMap<String, String>,
}

fn io(path: &Path, e: std::io::Error) -> SecretError {
    SecretError::Io(format!("{}: {e}", path.display()))
}

/// The entries of the file at `path`, by name. A missing file holds none. A file this build
/// cannot parse, of another format, a symlink, or not private to the effective uid is
/// [`SecretError::Cipher`]: it is never overwritten.
pub(crate) fn read_entries(path: &Path) -> Result<BTreeMap<String, String>, SecretError> {
    let Some(mut f) = open_private(path)? else {
        return Ok(BTreeMap::new());
    };
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).map_err(|e| io(path, e))?;
    let file: SecretsFile = serde_json::from_slice(&bytes)
        .map_err(|e| SecretError::Cipher(format!("{}: not a secrets file: {e}", path.display())))?;
    if file.format != FORMAT {
        return Err(SecretError::Cipher(format!(
            "{}: secrets file format {}, but this build reads only format {FORMAT}; there is \
             no migration before release, so clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage) and start again",
            path.display(),
            file.format
        )));
    }
    Ok(file.secrets)
}

/// `entries` as the file's bytes.
pub(crate) fn encode(entries: BTreeMap<String, String>) -> Vec<u8> {
    serde_json::to_vec(&SecretsFile {
        format: FORMAT,
        secrets: entries,
    })
    .expect("the secrets map serializes")
}

/// The temp file a write goes through: `<path>.tmp`.
pub(crate) fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

/// Removes a temp file a crashed write left behind. Best effort: a later write truncates it
/// anyway.
pub(crate) fn remove_stale_temp(path: &Path) {
    let _ = std::fs::remove_file(temp_path(path));
}

fn parent(path: &Path) -> Result<&Path, SecretError> {
    path.parent()
        .ok_or_else(|| SecretError::Io(format!("{}: no parent directory", path.display())))
}

/// Replaces `path` with `bytes` so that a crash leaves either the old file or the new one:
/// writes [`temp_path`] (mode 0600, never through a symlink), syncs it and renames it over
/// `path`. Creates the directory (0700) if it is missing. On an error after the temp file is
/// opened, the temp file is removed. The change is durable only after [`sync_dir`].
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<(), SecretError> {
    let dir = parent(path)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| io(dir, e))?;
    let tmp = temp_path(path);
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| io(&tmp, e))?;
    // A stale temp file keeps its old mode through O_TRUNC; the new file must be 0600.
    let written = f
        .set_permissions(Permissions::from_mode(0o600))
        .and_then(|()| f.write_all(bytes))
        .and_then(|()| f.sync_all())
        .map_err(|e| io(&tmp, e));
    drop(f);
    let renamed = written.and_then(|()| std::fs::rename(&tmp, path).map_err(|e| io(path, e)));
    if renamed.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    renamed
}

/// Syncs the directory of `path`, making a [`replace`] of it durable.
pub(crate) fn sync_dir(path: &Path) -> Result<(), SecretError> {
    let dir = parent(path)?;
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| io(dir, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A write that fails after the temp file exists (here the rename: the target is a
    /// non-empty directory) leaves no temp file behind.
    #[test]
    fn failed_write_removes_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.sealed");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("x"), b"x").unwrap();
        assert!(replace(&path, b"{}").is_err());
        assert!(!temp_path(&path).exists());
    }
}
