//! The agent's data directory and its exclusive lock.
//!
//! ```text
//! <root>/LOCK                     held (flock) for as long as a DataDir is open
//! <root>/db/harness.db            Durable, opened by the SQLite facade
//! <root>/db/ext/                  per-extension databases
//! <root>/policy/policy.db         Rust only; no facade can name it
//! <root>/vfs/{files,inbox,workspace,extensions}/
//! <root>/keys/secret.key          FileKeyCipher key (Linux; Android interim until 1b)
//! <root>/keys/secrets.sealed      every secret, one sealed file (SecretStore)
//! ```
//!
//! Only one [`DataDir`] per root can be open at a time, across processes and within one: a
//! second [`DataDir::open`] fails with [`DataDirError::Locked`] until the first is dropped.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

/// Lock file inside the root.
const LOCK: &str = "LOCK";
/// The VFS mounts, each a directory under `vfs/`.
const VFS_MOUNTS: [&str; 4] = ["files", "inbox", "workspace", "extensions"];

#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    #[error("data directory is locked")]
    Locked,
    #[error("io: {0}")]
    Io(String),
}

/// An open data directory: the layout exists and `LOCK` is held until this is dropped.
#[derive(Debug)]
pub struct DataDir {
    root: PathBuf,
    /// Holds the lock; closing the file releases it.
    _lock: File,
}

impl DataDir {
    /// Takes the lock on `<root>/LOCK` (creating `root` if needed), then creates the layout.
    pub fn open(root: PathBuf) -> Result<Self, DataDirError> {
        let io =
            |what: &Path, e: std::io::Error| DataDirError::Io(format!("{}: {e}", what.display()));
        std::fs::create_dir_all(&root).map_err(|e| io(&root, e))?;
        let lock_path = root.join(LOCK);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| io(&lock_path, e))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(DataDirError::Locked),
            Err(TryLockError::Error(e)) => return Err(io(&lock_path, e)),
        }
        let dir = Self { root, _lock: lock };
        let mut dirs = vec![dir.ext_db_dir(), dir.policy_dir()];
        dirs.extend(VFS_MOUNTS.iter().map(|m| dir.vfs_root().join(m)));
        for d in dirs {
            std::fs::create_dir_all(&d).map_err(|e| io(&d, e))?;
        }
        Ok(dir)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The SQLite facade's directory (`harness.db`, `telemetry.db`).
    pub fn db_dir(&self) -> PathBuf {
        self.root.join("db")
    }

    /// Extension databases (`ext/<namespace>.db`).
    pub fn ext_db_dir(&self) -> PathBuf {
        self.db_dir().join("ext")
    }

    /// The policy database, outside every facade's reach.
    pub fn policy_db(&self) -> PathBuf {
        self.policy_dir().join("policy.db")
    }

    /// Parent of the VFS mounts (`files`, `inbox`, `workspace`, `extensions`).
    pub fn vfs_root(&self) -> PathBuf {
        self.root.join("vfs")
    }

    /// Where [`FileKeyCipher`](crate::secrets::FileKeyCipher) keeps its key file; created by
    /// it, not by [`DataDir::open`].
    pub fn keys_dir(&self) -> PathBuf {
        self.root.join("keys")
    }

    /// The sealed secrets file ([`SecretStore`](crate::secrets::SecretStore)), in
    /// [`Self::keys_dir`].
    pub fn secrets_file(&self) -> PathBuf {
        self.keys_dir().join(crate::secrets::SECRETS_FILE)
    }

    fn policy_dir(&self) -> PathBuf {
        self.root.join("policy")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_is_exclusive_until_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("data");
        let first = DataDir::open(root.clone()).unwrap();
        assert!(matches!(
            DataDir::open(root.clone()),
            Err(DataDirError::Locked)
        ));
        drop(first);
        let again = DataDir::open(root.clone()).unwrap();
        assert_eq!(again.root(), root);
        assert_eq!(again.policy_db(), root.join("policy/policy.db"));
        assert!(root.join("db/ext").is_dir() && root.join("vfs/inbox").is_dir());
        assert!(!again.keys_dir().exists());
        assert_eq!(again.secrets_file(), root.join("keys/secrets.sealed"));
    }
}
