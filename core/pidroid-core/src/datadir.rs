//! The agent's data directory and its exclusive lock.
//!
//! ```text
//! <root>/LOCK                     held (flock) for as long as a DataDir is open
//! <root>/db/harness.db            Durable, opened by the SQLite facade
//! <root>/db/ext/                  per-extension databases
//! <root>/policy/policy.db         Rust only; no facade can name it
//! <root>/vfs/{files,inbox,workspace,extensions}/
//! <root>/keys/secret.key          FileKeyCipher key file: [format 1][wrapper kind][wrapped key]
//! <root>/keys/secrets.sealed      every secret, one sealed file (SecretStore)
//! ```
//!
//! Only one [`DataDir`] per root can be open at a time, across processes and within one: a
//! second [`DataDir::open`] fails with [`DataDirError::Locked`] until the first is dropped.
//!
//! A restore ([`crate::export::restore`]) swaps directories through `<root>/.replaced` and
//! `<root>/.restore-staging`; [`DataDir::open`] rolls back one that was interrupted before it
//! committed (see [`roll_back_restore`]).

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

/// Lock file inside the root.
const LOCK: &str = "LOCK";
/// The VFS mounts, each a directory under `vfs/`.
const VFS_MOUNTS: [&str; 4] = ["files", "inbox", "workspace", "extensions"];
/// Where a restore unpacks and checks an archive.
pub(crate) const RESTORE_STAGING: &str = ".restore-staging";
/// Where a restore moves the directories it replaces, until it commits.
pub(crate) const REPLACED: &str = ".replaced";
/// `.replaced` once the restore has committed (renamed in one step), deleted afterwards.
pub(crate) const REPLACED_DONE: &str = ".replaced-done";
/// Prefix of an export's snapshot directory (`.export-<random>`).
pub(crate) const EXPORT_STAGING_PREFIX: &str = ".export-";
/// The directories a restore replaces, relative to the root; `keys/` is never among them.
pub(crate) const SWAPPED: [&str; 6] = [
    "db",
    "policy",
    "vfs/files",
    "vfs/extensions",
    "vfs/workspace",
    "vfs/inbox",
];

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
        // flock(2) directly: std's `File::try_lock` is "not supported" on Android.
        // SAFETY: `lock` is an open file for the whole call.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let e = std::io::Error::last_os_error();
            return Err(match e.raw_os_error() {
                Some(libc::EWOULDBLOCK) => DataDirError::Locked,
                _ => io(&lock_path, e),
            });
        }
        roll_back_restore(&root).map_err(|e| io(&root, e))?;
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

/// Undoes a restore interrupted before it committed, then removes what any restore or export
/// left behind. Each directory in `.replaced` is moved back over whatever is in its place (a
/// staged directory already moved in, or nothing); then `.replaced`, `.replaced-done`,
/// `.restore-staging` and `.export-*` are deleted. Runs under the lock.
pub(crate) fn roll_back_restore(root: &Path) -> std::io::Result<()> {
    let replaced = root.join(REPLACED);
    if replaced.exists() {
        for rel in SWAPPED {
            let old = replaced.join(rel);
            if old.exists() {
                let live = root.join(rel);
                if live.exists() {
                    std::fs::remove_dir_all(&live)?;
                }
                std::fs::rename(&old, &live)?;
            }
        }
        sync_dir(root)?;
        std::fs::remove_dir_all(&replaced)?;
    }
    for name in [REPLACED_DONE, RESTORE_STAGING] {
        let p = root.join(name);
        if p.exists() {
            std::fs::remove_dir_all(&p)?;
        }
    }
    for e in std::fs::read_dir(root)? {
        let e = e?;
        if e.file_name()
            .to_string_lossy()
            .starts_with(EXPORT_STAGING_PREFIX)
        {
            std::fs::remove_dir_all(e.path())?;
        }
    }
    Ok(())
}

/// Flushes `dir`'s entries (renames into or out of it) to disk.
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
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
