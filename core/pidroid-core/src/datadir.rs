//! The agent's data directory and its exclusive lock.
//!
//! ```text
//! <root>/LOCK                     held (flock) for as long as a DataDir is open
//! <root>/db/harness.db            Durable, opened by the SQLite facade
//! <root>/db/surfaces.db           Home's pinned surfaces; Rust only (the facade refuses it)
//! <root>/policy/policy.db         Rust only; no facade can name it
//! <root>/vfs/{files,inbox,workspace,extensions}/
//! <root>/vfs/resources/           the bundled resources, unpacked at start (crate::resources);
//!                                 read-only to the runtime, never exported or restored
//! <root>/config/instructions.md  the user's standing instructions; outside the VFS, written only
//!                                 by the trusted Settings page (F1), exported and restored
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
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rustix::fs::{flock, FlockOperation};
use rustix::io::Errno;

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
pub(crate) const SWAPPED: [&str; 7] = [
    "db",
    "policy",
    "config",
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
        // flock(2) (LOCK_EX | LOCK_NB): std's `File::try_lock` is "not supported" on Android.
        match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(Errno::WOULDBLOCK) => return Err(DataDirError::Locked),
            Err(e) => return Err(io(&lock_path, e.into())),
        }
        roll_back_restore(&root).map_err(|e| io(&root, e))?;
        let dir = Self { root, _lock: lock };
        let mut dirs = vec![dir.db_dir(), dir.policy_dir(), dir.config_dir()];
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

    /// The user's configuration, outside the VFS (`instructions.md`).
    pub fn config_dir(&self) -> PathBuf {
        self.root.join(CONFIG)
    }

    fn policy_dir(&self) -> PathBuf {
        self.root.join("policy")
    }
}

/// The user's configuration directory, relative to the root.
pub(crate) const CONFIG: &str = "config";
/// The user's instructions, relative to the root.
pub(crate) const INSTRUCTIONS: &str = "config/instructions.md";
/// The most UTF-8 bytes of user instructions [`write_instructions`] accepts (32 KiB).
pub const MAX_INSTRUCTIONS_BYTES: usize = 32 * 1024;

/// Reads the user's instructions under the data directory `root`: `""` when the file is
/// absent. At most twice [`MAX_INSTRUCTIONS_BYTES`] are read (a longer file, which only a
/// change outside PiDroid can make, is cut by the section anyway); bytes that are not UTF-8
/// become U+FFFD.
pub fn read_instructions(root: &Path) -> io::Result<String> {
    let f = match File::open(root.join(INSTRUCTIONS)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    f.take(2 * MAX_INSTRUCTIONS_BYTES as u64)
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// Replaces the user's instructions under the data directory `root` with `text` atomically
/// (a synced temporary file in `config/`, renamed over the old one, then the directory
/// synced). The caller checks the length ([`MAX_INSTRUCTIONS_BYTES`]).
pub fn write_instructions(root: &Path, text: &str) -> io::Result<()> {
    let dir = root.join(CONFIG);
    std::fs::create_dir_all(&dir)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".instructions-")
        .tempfile_in(&dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(root.join(INSTRUCTIONS)).map_err(|e| e.error)?;
    sync_dir(&dir)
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
        assert!(root.join("db").is_dir() && root.join("vfs/inbox").is_dir());
        assert_eq!(again.config_dir(), root.join("config"));
        assert!(root.join("config").is_dir());
        assert!(!again.keys_dir().exists());
        assert_eq!(again.secrets_file(), root.join("keys/secrets.sealed"));
    }

    #[test]
    fn instructions_read_and_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert_eq!(read_instructions(root).unwrap(), "");
        write_instructions(root, "one").unwrap();
        write_instructions(root, "two").unwrap();
        assert_eq!(read_instructions(root).unwrap(), "two");
        let names: Vec<_> = std::fs::read_dir(root.join(CONFIG))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["instructions.md"], "no temporary file left");
        std::fs::write(root.join(INSTRUCTIONS), b"a\xffb").unwrap();
        assert_eq!(read_instructions(root).unwrap(), "a\u{FFFD}b");
    }
}
