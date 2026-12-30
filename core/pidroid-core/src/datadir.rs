//! The agent's data directory and its exclusive lock.
//!
//! ```text
//! <root>/LOCK                     held (flock) for as long as a DataDir is open
//! <root>/db/harness.db            Durable, opened by the SQLite facade
//! <root>/db/opened-by.json        the Pi Durable version that last opened harness.db
//!                                 (crate::backup::OpenedBy); Rust only (the facade names only
//!                                 `*.db`), written atomically, not exported
//! <root>/db/restored-export       left by a restore beside the archive's stamp: harness.db
//!                                 came from an export (crate::backup); removed at the next start
//! <root>/db/models.db             the providers' fetched model lists, a cache of the runtime
//!                                 (runtime-js/src/models-store.ts), opened by the SQLite facade
//! <root>/db/surfaces.db           Home's pinned surfaces and the UI slot surfaces; Rust only
//!                                 (the facade refuses it)
//! <root>/policy/policy.db         Rust only; no facade can name it
//! <root>/ext-commands.json       the extensions' `/` commands and load order as last booted
//!                                 (crate::ui_runs::ExtCommands), so they are listed before the
//!                                 next boot; written through `ext-commands.tmp`, not exported
//! <root>/vfs/{files,inbox,workspace,extensions}/
//!                                 attachments in inbox/attachments/<conversation id>/<stamp>/
//! <root>/vfs/resources/           the bundled resources, unpacked at start (crate::resources);
//!                                 read-only to the runtime, never exported or restored
//! <root>/config/instructions.md  the user's standing instructions; outside the VFS, written only
//!                                 by the trusted Settings page (F1), exported and restored
//! <root>/config/skills.json      the skills' review record (crate::skills); outside the VFS,
//!                                 written only by trusted UI, exported and restored
//! <root>/config/mcp.json         the MCP servers (crate::mcp); outside the VFS, written only
//!                                 by trusted UI and by a sign-in (Rust), exported and restored;
//!                                 their tokens and sign-ins are in keys/secrets.sealed, which
//!                                 export excludes
//! <root>/config/providers.json   the custom providers (crate::providers::custom); outside the
//!                                 VFS, written only by trusted UI, exported and restored; their
//!                                 keys are in keys/secrets.sealed, which export excludes
//! <root>/js/version              PiDroid's JavaScript data layout (crate::jsbuild); `js/base/` is
//!                                 the source the APK carries, unpacked at start (read-only,
//!                                 never exported)
//! <root>/js/overlay/             the local edits to that source, as numbered generations
//!                                 (crate::jsbuild::GenerationStore): `version`, `active`,
//!                                 `<id>/{files/,meta.json,index.json,parked}`; exported and
//!                                 restored (format 3), except `boot.json`,
//!                                 `reconcile-*.json` and `pending` markers, which are this
//!                                 device's own; `js/cache/` is never exported
//! <root>/packages/                  the package store (crate::jsbuild::packages::PackageStore):
//!                                 `downloaded/<sha512 hex>/{pkg.tgz,meta.json,files/}` and
//!                                 `staging/`, emptied when the store is opened; not exported.
//!                                 `incoming/<sha512 hex>.tgz`: compressed files a restore brought,
//!                                 stored when first needed. A backup holds, as
//!                                 `packages/<hex>.tgz`, those installed extensions are built with
//! <root>/keys/secret.key          FileKeyCipher key file: [format 1][wrapper kind][wrapped key]
//! <root>/keys/secrets.sealed      every secret, one sealed file (SecretStore)
//! <root>/ext-staging/<proposal>/  a proposed extension's snapshot (crate::ext::ExtensionStore);
//!                                 not exported, emptied by a restore
//! <root>/cache/ext-js/            the transpile cache (crate::ext::TranspileCache); not exported
//! <root>/diff-guard/<sha256>      a marker of a diff comparison under way (crate::review::diff); one left behind
//!                                 keeps that pair from being compared unasked; cleared by a new build of the app,
//!                                 not exported
//! <root>/ext-builds/<name>/<version>/
//!                                 an extension built with its packages (crate::ext::bundle);
//!                                 derived, not exported
//! <root>/build-memory.json         what the memory-limited package builds needed and got
//!                                 (crate::jsbuild::packages::recorded_builds); not exported
//! <root>/backups/pre-durable-<v>/harness.db
//!                                 harness.db as it was before Pi Durable <v> first opened it
//!                                 (crate::backup); one generation, never exported, emptied by a
//!                                 restore; `backups/.partial-*` is a copy being written
//! ```
//!
//! ## Stored formats
//!
//! Every format PiDroid stores, and the constant that versions it. A change that breaks one
//! bumps its constant and migrates data written by the last release (`AGENTS.md`, "Data
//! compatibility"): `policy.db` and `surfaces.db` migrate 2.0.0's versions
//! ([`crate::policy::RELEASE_2_0_0`], [`crate::surfaces::RELEASE_2_0_0`]). The test
//! `format_versions_pinned` (`tests/backup.rs`) pins each to the release fixtures
//! (`tests/fixtures/datadir-<version>/`), so a bump without a migration fails a test instead of
//! refusing a user's data. A new file or a new audit kind is not a bump.
//!
//! | Format | Where | Version constant |
//! |---|---|---|
//! | Policy database | `policy/policy.db` (`PRAGMA user_version`) | [`crate::policy::SCHEMA_VERSION`] |
//! | Sealed secrets | `keys/secrets.sealed` (`format`) | [`crate::secrets::SECRETS_FORMAT`] |
//! | Key file | `keys/secret.key` (first byte) | [`crate::secrets::KEY_FILE_FORMAT`] |
//! | Skills record | `config/skills.json` (`version`) | [`crate::skills::RECORD_VERSION`] |
//! | Custom providers | `config/providers.json` (`version`) | [`crate::providers::custom::CONFIG_VERSION`] |
//! | MCP servers | `config/mcp.json` (`version`) | [`crate::mcp::config::CONFIG_VERSION`] |
//! | Pinned and slot surfaces | `db/surfaces.db` (`PRAGMA user_version`) | [`crate::surfaces::SURFACES_VERSION`] |
//! | Durable stamp | `db/opened-by.json` (its shape, [`crate::backup::OpenedBy`]) | none: one field |
//! | PiDroid's JavaScript data | `js/version` (the number) | [`crate::jsbuild::JS_DATA_VERSION`] |
//! | JavaScript overlay generations | `js/overlay/version` (the number) | [`crate::jsbuild::OVERLAY_VERSION`] |
//! | Package store entry | `packages/downloaded/<hex>/meta.json` (`format`) | [`crate::jsbuild::packages::STORE_FORMAT`] |
//! | Extension build | `ext-builds/<name>/<version>/build.json` (`format`) | 1 ([`crate::ext::bundle`]); another is built again |
//! | Build memory record | `build-memory.json` (`format`), never in a backup | 1 ([`crate::jsbuild::packages::recorded_builds`]); another is read as empty |
//! | Export archive | `manifest.json` (`format`) | [`crate::export::FORMAT`] |
//!
//! `db/models.db` has no version: an entry the runtime cannot read counts as absent and is fetched
//! again.
//!
//! Durable's own `harness.db` is versioned by Pi Durable, which migrates it; the core backs it up
//! first ([`crate::backup`]).
//!
//! Only one [`DataDir`] per root can be open at a time, across processes and within one: a
//! second [`DataDir::open`] fails with [`DataDirError::Locked`] (after a short wait, [`LOCK_WAIT`])
//! until the first is dropped.
//!
//! A restore ([`crate::export::restore`]) swaps directories through `<root>/.replaced` and
//! `<root>/.restore-staging`; [`DataDir::open`] rolls back one that was interrupted before it
//! committed (see [`roll_back_restore`]).

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
pub(crate) const SWAPPED: [(&str, &str); 11] = [
    ("db", "db"),
    ("policy", "policy"),
    ("config", "config"),
    ("vfs/files", "vfs/files"),
    ("vfs/extensions", "vfs/extensions"),
    ("packages/incoming", "packages-incoming"),
    ("vfs/workspace", "vfs/workspace"),
    ("vfs/inbox", "vfs/inbox"),
    ("js/overlay", "js/overlay"),
    ("js/git", "js/git"),
    // The skills alone, kept aside outside `vfs/files`, which a rollback would otherwise take
    // for the whole tree. After `vfs/files`, which holds them when it is moved itself.
    ("vfs/files/skills", "vfs/skills"),
];

#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    #[error("data directory is locked")]
    Locked,
    #[error("io: {0}")]
    Io(String),
}

/// [`DataDir::diff_cache_dir`] of the data directory `root`, which need not be open.
pub(crate) fn diff_cache_dir(root: &Path) -> PathBuf {
    root.join("cache/diffs")
}

/// The markers of diff comparisons under way ([`crate::review::diff`]) in the data directory `root`, made as needed.
pub(crate) fn diff_guard_dir(root: &Path) -> PathBuf {
    root.join("diff-guard")
}

/// An open data directory: the layout exists and `LOCK` is held until this is dropped.
#[derive(Debug)]
pub struct DataDir {
    root: PathBuf,
    /// Holds the lock; closing the file releases it.
    _lock: File,
}

/// How long [`DataDir::open`] waits for a held lock before it reports [`DataDirError::Locked`].
///
/// A flock belongs to the open file description, and a child that another thread forks shares
/// every one of them until its exec (O_CLOEXEC only acts at the exec). The converter forks
/// (`crate::convert::ChildRunner`, a `pre_exec` spawn), so a directory closed and reopened
/// while it does stays locked by the child for that window, which grows with the process's
/// size and the machine's load. A real holder keeps the lock past this wait.
const LOCK_WAIT: Duration = Duration::from_secs(1);
/// The poll interval within [`LOCK_WAIT`].
const LOCK_POLL: Duration = Duration::from_millis(10);

enum LockError {
    Held,
    Io(io::Error),
}

/// flock(2) `LOCK_EX | LOCK_NB` on `file`, retried for [`LOCK_WAIT`] while it is held (std's
/// `File::try_lock` is "not supported" on Android).
fn lock_exclusive(file: &File) -> Result<(), LockError> {
    let end = Instant::now() + LOCK_WAIT;
    loop {
        match flock(file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(()),
            Err(Errno::WOULDBLOCK) if Instant::now() < end => std::thread::sleep(LOCK_POLL),
            Err(Errno::WOULDBLOCK) => return Err(LockError::Held),
            Err(e) => return Err(LockError::Io(e.into())),
        }
    }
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
        lock_exclusive(&lock).map_err(|e| match e {
            LockError::Held => DataDirError::Locked,
            LockError::Io(e) => io(&lock_path, e),
        })?;
        roll_back_restore(&root).map_err(|e| io(&root, e))?;
        let dir = Self { root, _lock: lock };
        let mut dirs = vec![
            dir.db_dir(),
            dir.policy_dir(),
            dir.config_dir(),
            dir.ext_staging_dir(),
        ];
        dirs.extend(VFS_MOUNTS.iter().map(|m| dir.vfs_root().join(m)));
        for d in dirs {
            std::fs::create_dir_all(&d).map_err(|e| io(&d, e))?;
        }
        Ok(dir)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The SQLite facade's directory (`harness.db`, `telemetry.db`, `models.db`).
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

    /// The user's configuration, outside the VFS (`instructions.md`, `skills.json`, `mcp.json`).
    pub fn config_dir(&self) -> PathBuf {
        self.root.join(CONFIG)
    }

    /// Proposed extensions' snapshots, one directory per proposal, outside the VFS.
    pub fn ext_staging_dir(&self) -> PathBuf {
        self.root.join(EXT_STAGING)
    }

    /// The transpile cache ([`TranspileCache`](crate::ext::TranspileCache)); may be deleted at
    /// any time.
    pub fn ext_js_cache_dir(&self) -> PathBuf {
        self.root.join("cache/ext-js")
    }

    /// The diffs a review's screen pages ([`crate::review::diff`]); not created by [`DataDir::open`].
    pub(crate) fn diff_cache_dir(&self) -> PathBuf {
        diff_cache_dir(&self.root)
    }

    /// [`diff_guard_dir`].
    pub(crate) fn diff_guard_dir(&self) -> PathBuf {
        diff_guard_dir(&self.root)
    }

    /// The copies made before a Pi Durable upgrade ([`crate::backup`]); not created by
    /// [`DataDir::open`].
    pub fn backups_dir(&self) -> PathBuf {
        crate::backup::backups_dir(&self.root)
    }

    /// The builds of the extensions that run with packages ([`crate::ext::bundle`]); derived, made again when gone,
    /// and created when the first is made.
    pub fn ext_builds_dir(&self) -> PathBuf {
        self.root.join("ext-builds")
    }

    /// The package store.
    pub fn packages_dir(&self) -> PathBuf {
        self.root.join("packages")
    }

    fn policy_dir(&self) -> PathBuf {
        self.root.join("policy")
    }
}

/// Proposed extensions' snapshots, relative to the root.
pub(crate) const EXT_STAGING: &str = "ext-staging";
/// The user's configuration directory, relative to the root.
pub(crate) const CONFIG: &str = "config";
/// The user's instructions, relative to the root.
pub(crate) const INSTRUCTIONS: &str = "config/instructions.md";
/// The skills' review record ([`crate::skills::SkillRecord`]), relative to the root.
pub(crate) const SKILLS_RECORD: &str = "config/skills.json";
/// The MCP servers ([`crate::mcp::McpStore`]), relative to the root.
pub(crate) const MCP_CONFIG: &str = "config/mcp.json";
/// The custom providers ([`crate::providers::custom::CustomStore`]), relative to the root.
pub(crate) const PROVIDERS_CONFIG: &str = "config/providers.json";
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
        for (rel, aside) in SWAPPED {
            let old = replaced.join(aside);
            if old.symlink_metadata().is_ok() {
                let live = root.join(rel);
                match live.symlink_metadata() {
                    Ok(m) if m.is_dir() => std::fs::remove_dir_all(&live)?,
                    Ok(_) => std::fs::remove_file(&live)?,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
                std::fs::rename(&old, &live)?;
            }
        }
        // The source folder's record (`crate::jsbuild::follow`), set aside just before a restore commits.
        let record = replaced.join(crate::jsbuild::follow::RECORD_PATH);
        if record.symlink_metadata().is_ok() {
            std::fs::rename(&record, root.join(crate::jsbuild::follow::RECORD_PATH))?;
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

    /// A child forked by another thread (the converter's `pre_exec` spawn) shares every open
    /// file description until its exec, `LOCK`'s too: closing ours then leaves the flock held
    /// by the child for that window. A reopen in it still succeeds once the child execs.
    ///
    /// Two pipes order the steps: the child reports from `pre_exec` that it has forked, then
    /// blocks until the parent lets it go on to exec.
    #[cfg(unix)]
    #[test]
    fn reopen_while_a_forked_child_holds_the_lock_fd() {
        use std::fs::File;
        use std::io::{Read, Write};
        use std::mem::ManuallyDrop;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::process::CommandExt;
        use std::process::Command;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("data");
        let first = DataDir::open(root.clone()).unwrap();
        let (mut forked_rx, forked_tx) = std::io::pipe().unwrap();
        let (go_rx, mut go_tx) = std::io::pipe().unwrap();
        let (forked_fd, go_fd) = (forked_tx.as_raw_fd(), go_rx.as_raw_fd());
        let spawner = std::thread::spawn(move || {
            let mut cmd = Command::new("true");
            // SAFETY: one write(2) and one read(2) on pipe fds the fork inherited, with no
            // allocation: async-signal-safe. `ManuallyDrop` leaves the fds open.
            unsafe {
                cmd.pre_exec(move || {
                    ManuallyDrop::new(File::from_raw_fd(forked_fd)).write_all(&[1])?;
                    ManuallyDrop::new(File::from_raw_fd(go_fd)).read_exact(&mut [0])?;
                    Ok(())
                });
            }
            let status = cmd.status().unwrap();
            drop((forked_tx, go_rx));
            status
        });
        // The child has forked, holds a copy of `first`'s LOCK fd and waits before its exec.
        forked_rx.read_exact(&mut [0]).unwrap();
        drop(first);
        assert!(
            matches!(DataDir::open(root.clone()), Err(DataDirError::Locked)),
            "the forked child holds the lock"
        );
        go_tx.write_all(&[1]).unwrap();
        // The child has exec'd and exited, so its copy of the fd is closed.
        assert!(spawner.join().unwrap().success());
        let again = DataDir::open(root);
        assert!(again.is_ok(), "{again:?}");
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
