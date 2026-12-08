//! The backup before a Pi Durable upgrade (`DESIGN` W10, narrowed to Durable's `harness.db`: plan
//! Decision 18).
//!
//! Pi Durable migrates `db/harness.db` itself (its `SqliteStorage` schema upgrades) when a newer
//! Durable first opens it, and Rust cannot read Durable's schema version. So the core stamps the
//! data directory with the Durable version that last opened it, `db/opened-by.json`
//! ([`OpenedBy`]), and before a different bundled version first opens `harness.db` it copies the
//! database to `backups/pre-durable-<bundled>/harness.db` ([`backup_before_upgrade`]). The agent
//! calls it with the core's own [`DURABLE_VERSION`](pidroid_runtime::bundle::DURABLE_VERSION)
//! before it spawns the runtime child, so the child, which is hostile, never chooses whether a
//! backup runs or what it is called.
//!
//! One generation is kept: the next upgrade's copy replaces the last (Known limits). The copy
//! is never exported ([`crate::export`] archives an allow-list), and a restore of an export
//! empties `backups/`. The trusted Settings page can put the copy back
//! ([`restore_preupdate_copy`]).
//!
//! A restore of an export ([`crate::export::restore`]) brings back the exporting install's stamp
//! (from the archive's manifest) and leaves a marker, [`RESTORED_MARKER`], beside it, so the next
//! start knows that `harness.db` came from an archive: the archive is the user's copy, and no
//! backup is made of it (F32's departure; Known limits).

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::datadir::{sync_dir, DataDir};
use crate::policy::{AuditEvent, AuditKind, PolicyStore};

/// The stamp's file name, in `db/`.
pub const STAMP: &str = "opened-by.json";
/// The marker [`crate::export::restore`] leaves in `db/` beside the archive's stamp: the
/// databases came from an export.
pub const RESTORED_MARKER: &str = "restored-export";
/// The backups' directory, relative to the data directory's root.
pub const BACKUPS: &str = "backups";
/// The prefix of a backup's directory in [`BACKUPS`]: `pre-durable-<bundled version>`.
pub const PRE_DURABLE_PREFIX: &str = "pre-durable-";
/// The prefix of a backup still being written; never trusted, removed by the next backup.
const PARTIAL_PREFIX: &str = ".partial-";
/// Prefix of the staging directory a restore of the pre-update copy writes in `db/`. One left by
/// a crash is never trusted: it is removed at the next start and never exported.
pub(crate) const RESTORE_PREFIX: &str = ".harness-restore-";
/// The most bytes of a stamp file that are read; a longer one is unreadable.
const MAX_STAMP_BYTES: u64 = 4096;
/// Durable's database, in `db/`.
const HARNESS_DB: &str = crate::agent::HARNESS_DB;
const MIB: u64 = 1 << 20;

/// `db/opened-by.json`: the Pi Durable version that last opened this data directory's
/// `harness.db`. Written atomically (a synced temporary file renamed over the old one, then the
/// directory synced).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenedBy {
    pub durable: String,
}

/// What [`backup_before_upgrade`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupOutcome {
    /// No `harness.db` yet (a fresh directory): only the stamp was written.
    Fresh,
    /// The stamp already names the bundled version: nothing was done.
    Unchanged,
    /// `harness.db` came from a restored export, made by an older (or unknown) version: no
    /// backup (the archive is the user's copy); the stamp was written.
    RestoredExport { from: Option<String> },
    /// `harness.db` was copied to `path` (`bytes` long), then the stamp was written. `from` is
    /// the old stamp's version: `None` when it was missing or unreadable (F32).
    BackedUp {
        from: Option<String>,
        path: PathBuf,
        bytes: u64,
    },
}

/// Why the agent may not open `harness.db`. The `Display` text is the user's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupError {
    /// Too little free space for the copy (the Copy refusal; nothing was changed).
    #[error(
        "PiDroid needs {needed_mb} MB free to back up your conversations before updating them. \
         Free some space and open PiDroid again."
    )]
    NoSpace { needed_mb: u64 },
    /// The data was last opened by a newer Durable than this build's: opening it could break
    /// it, so the agent does not start (a restored export from a newer PiDroid, say).
    #[error(
        "This data was saved by a newer version of PiDroid (Pi Durable {stamp}, this version has \
         {bundled}). Update PiDroid, or restore a backup made by this version."
    )]
    Newer { stamp: String, bundled: String },
    #[error("PiDroid could not back up your conversations before updating them ({0}).")]
    Io(String),
}

fn io_err(what: &Path) -> impl Fn(io::Error) -> BackupError + '_ {
    move |e| BackupError::Io(format!("{}: {e}", what.display()))
}

/// The data directory's backups (`<root>/backups`).
pub fn backups_dir(root: &Path) -> PathBuf {
    root.join(BACKUPS)
}

/// The stamp as read: `Ok(None)` when it is absent, `Err(())` when it is unreadable (not a
/// valid [`OpenedBy`], or over [`MAX_STAMP_BYTES`]).
fn read_stamp(db_dir: &Path) -> io::Result<Result<Option<OpenedBy>, ()>> {
    let f = match File::open(db_dir.join(STAMP)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Ok(None)),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    f.take(MAX_STAMP_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_STAMP_BYTES {
        return Ok(Err(()));
    }
    Ok(match serde_json::from_slice::<OpenedBy>(&bytes) {
        Ok(s) if valid_version(&s.durable) => Ok(Some(s)),
        _ => Err(()),
    })
}

/// The version the stamp in `db_dir` names, when it is present and readable.
pub(crate) fn current_stamp(db_dir: &Path) -> Option<String> {
    match read_stamp(db_dir) {
        Ok(Ok(Some(s))) => Some(s.durable),
        _ => None,
    }
}

/// A version as Durable's `package.json` holds one: 1 to 64 bytes of ASCII letters, digits,
/// `.`, `-` and `+`.
pub(crate) fn valid_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= pidroid_runtime::bundle::MAX_DURABLE_VERSION_BYTES
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

/// Writes `stamp` to `db_dir` atomically.
pub(crate) fn write_stamp(db_dir: &Path, stamp: &OpenedBy) -> io::Result<()> {
    let bytes = serde_json::to_vec(stamp).map_err(io::Error::other)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".opened-by-")
        .tempfile_in(db_dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(db_dir.join(STAMP)).map_err(|e| e.error)?;
    sync_dir(db_dir)
}

/// Whether `stamp` is a newer version than `bundled`: both `major.minor.patch` (a `-` or `+`
/// suffix ignored) and `stamp`'s numbers greater. Anything that does not parse is not newer.
pub(crate) fn is_newer(stamp: &str, bundled: &str) -> bool {
    fn parse(v: &str) -> Option<Vec<u64>> {
        let core = v.split(['-', '+']).next()?;
        core.split('.').map(|n| n.parse().ok()).collect()
    }
    match (parse(stamp), parse(bundled)) {
        (Some(s), Some(b)) => s > b,
        _ => false,
    }
}

/// The size of `harness.db` and its WAL, or `None` when there is no `harness.db`.
fn db_bytes(db_dir: &Path) -> io::Result<Option<u64>> {
    let size = |p: PathBuf| match std::fs::metadata(&p) {
        Ok(m) => Ok(Some(m.len())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let Some(db) = size(db_dir.join(HARNESS_DB))? else {
        return Ok(None);
    };
    let wal = size(db_dir.join(format!("{HARNESS_DB}-wal")))?.unwrap_or(0);
    Ok(Some(db + wal))
}

/// Free bytes for an unprivileged user on the file system holding `path` (`statvfs`).
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let s = rustix::fs::statvfs(path)?;
    Ok(s.f_bavail.saturating_mul(s.f_frsize))
}

/// Backs up `harness.db` before Pi Durable `bundled` (the core's own
/// [`DURABLE_VERSION`](pidroid_runtime::bundle::DURABLE_VERSION), never the runtime child's)
/// first opens it, then stamps the directory with `bundled`. Run under `dir`'s lock, before the
/// runtime opens storage. `free_bytes` reports the free space at a path (tests pass their own;
/// the agent [`free_bytes`]).
///
/// - No `harness.db` (a fresh directory): it writes the stamp ([`BackupOutcome::Fresh`]).
/// - The stamp names `bundled`: nothing ([`BackupOutcome::Unchanged`]).
/// - The stamp names a newer version: [`BackupError::Newer`]; no backup, no stamp, and the agent
///   does not start (opening it with an older Durable could break it).
/// - A restored export ([`RESTORED_MARKER`]) with an older, missing or unreadable stamp: **no
///   backup**, since the archive the user restored from is the copy (F32's departure, in Known
///   limits: a restored older export migrates with no backup). The stamp is written and the
///   marker removed ([`BackupOutcome::RestoredExport`]).
/// - Otherwise (an older stamp, or a missing or unreadable one next to an existing
///   `harness.db`, F32): it checks that the free space is at least the size of `harness.db` and
///   its WAL plus 10 % ([`BackupError::NoSpace`] otherwise, changing nothing), copies the
///   database with SQLite's online backup API into `backups/.partial-<random>/`, syncs it,
///   replaces any older generation with it under `backups/pre-durable-<bundled>/` (one rename),
///   audits `BackupMade`, and only then writes the stamp. A crash before the rename leaves only
///   a `.partial-` directory, never trusted and removed by the next try; one before the stamp
///   makes the next start back up again.
pub fn backup_before_upgrade(
    dir: &DataDir,
    bundled: &str,
    free_bytes: impl Fn(&Path) -> io::Result<u64>,
) -> Result<BackupOutcome, BackupError> {
    backup_inner(dir, bundled, &free_bytes, false)
}

/// Test-only: [`backup_before_upgrade`] that stops, as a crash would, once the copy is written
/// and synced in its `.partial-` directory, before it is renamed into place.
#[cfg(feature = "test-hooks")]
pub fn debug_backup_stop_after_copy(
    dir: &DataDir,
    bundled: &str,
    free_bytes: impl Fn(&Path) -> io::Result<u64>,
) -> Result<BackupOutcome, BackupError> {
    backup_inner(dir, bundled, &free_bytes, true)
}

fn backup_inner(
    dir: &DataDir,
    bundled: &str,
    free_bytes: &dyn Fn(&Path) -> io::Result<u64>,
    stop_after_copy: bool,
) -> Result<BackupOutcome, BackupError> {
    if !valid_version(bundled) {
        return Err(BackupError::Io(format!("bad bundled version {bundled:?}")));
    }
    let db_dir = dir.db_dir();
    remove_prefixed(&db_dir, RESTORE_PREFIX)?;
    let stamp_now = || {
        write_stamp(
            &db_dir,
            &OpenedBy {
                durable: bundled.to_string(),
            },
        )
        .map_err(io_err(&db_dir.join(STAMP)))
    };
    let marker = db_dir.join(RESTORED_MARKER);
    let clear_marker = || match std::fs::remove_file(&marker) {
        Ok(()) => sync_dir(&db_dir).map_err(io_err(&db_dir)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(&marker)(e)),
    };
    let Some(bytes) = db_bytes(&db_dir).map_err(io_err(&db_dir))? else {
        stamp_now()?;
        clear_marker()?;
        return Ok(BackupOutcome::Fresh);
    };
    let stamp = read_stamp(&db_dir).map_err(io_err(&db_dir.join(STAMP)))?;
    let from = match &stamp {
        Ok(Some(s)) => Some(s.durable.clone()),
        _ => None,
    };
    if let Some(v) = &from {
        if v == bundled {
            clear_marker()?;
            return Ok(BackupOutcome::Unchanged);
        }
        if is_newer(v, bundled) {
            return Err(BackupError::Newer {
                stamp: v.clone(),
                bundled: bundled.to_string(),
            });
        }
    }
    if marker.exists() {
        stamp_now()?;
        clear_marker()?;
        return Ok(BackupOutcome::RestoredExport { from });
    }

    let needed = bytes.saturating_add(bytes.div_ceil(10));
    let backups = backups_dir(dir.root());
    std::fs::create_dir_all(&backups).map_err(io_err(&backups))?;
    // An interrupted backup's leftover goes first, so its space counts as free.
    remove_prefixed(&backups, PARTIAL_PREFIX)?;
    let free = free_bytes(&backups).map_err(io_err(&backups))?;
    if free < needed {
        return Err(BackupError::NoSpace {
            needed_mb: needed.div_ceil(MIB),
        });
    }
    let partial = tempfile::Builder::new()
        .prefix(PARTIAL_PREFIX)
        .tempdir_in(&backups)
        .map_err(io_err(&backups))?
        .keep();
    let copy = partial.join(HARNESS_DB);
    crate::export::snapshot_db(&db_dir.join(HARNESS_DB), &copy)
        .map_err(|e| BackupError::Io(format!("copying {HARNESS_DB}: {e}")))?;
    File::open(&copy)
        .and_then(|f| f.sync_all())
        .map_err(io_err(&copy))?;
    sync_dir(&partial).map_err(io_err(&partial))?;
    sync_dir(&backups).map_err(io_err(&backups))?;
    if stop_after_copy {
        return Err(BackupError::Io("backup stopped by test hook".into()));
    }
    let copied = std::fs::metadata(&copy).map_err(io_err(&copy))?.len();
    // One generation: every older copy goes, then the new one is renamed into place.
    let target = backups.join(format!("{PRE_DURABLE_PREFIX}{bundled}"));
    for old in generations(&backups).map_err(io_err(&backups))? {
        std::fs::remove_dir_all(&old).map_err(io_err(&old))?;
    }
    std::fs::rename(&partial, &target).map_err(io_err(&target))?;
    sync_dir(&backups).map_err(io_err(&backups))?;
    let policy = PolicyStore::open(&dir.policy_db())
        .map_err(|e| BackupError::Io(format!("recording the backup: {e}")))?;
    policy
        .try_record(&AuditEvent {
            ext: None,
            kind: AuditKind::BackupMade {
                from: from.clone().unwrap_or_default(),
                to: bundled.to_string(),
                bytes: copied,
            },
        })
        .map_err(|e| BackupError::Io(format!("recording the backup: {e}")))?;
    drop(policy);
    stamp_now()?;
    Ok(BackupOutcome::BackedUp {
        from,
        path: target.join(HARNESS_DB),
        bytes: copied,
    })
}

/// The finished backups (`pre-durable-*` directories) in `backups`.
fn generations(backups: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = vec![];
    match std::fs::read_dir(backups) {
        Ok(entries) => {
            for e in entries {
                let e = e?;
                if e.file_name()
                    .to_string_lossy()
                    .starts_with(PRE_DURABLE_PREFIX)
                    && e.file_type()?.is_dir()
                {
                    out.push(e.path());
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    out.sort();
    Ok(out)
}

/// Removes what an interrupted backup (`backups/.partial-*`) or restore
/// (`db/.harness-restore-*`) left in `dir`: every entry whose name starts with `prefix`. A
/// missing `dir` has nothing to remove.
fn remove_prefixed(dir: &Path, prefix: &str) -> Result<(), BackupError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(it) => it,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_err(dir)(e)),
    };
    for e in entries {
        let e = e.map_err(io_err(dir))?;
        if e.file_name().to_string_lossy().starts_with(prefix) {
            let p = e.path();
            let gone = if e.file_type().map_err(io_err(&p))?.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
            gone.map_err(io_err(&p))?;
        }
    }
    Ok(())
}

/// The pre-update copy of `harness.db` under the data directory `root`, when one exists: the
/// `harness.db` in the newest finished `backups/pre-durable-*` directory. A `.partial-` copy is
/// never one.
pub fn preupdate_copy(root: &Path) -> Option<PathBuf> {
    generations(&backups_dir(root))
        .ok()?
        .into_iter()
        .rev()
        .map(|d| d.join(HARNESS_DB))
        .find(|p| p.is_file())
}

/// Puts the pre-update copy back as `harness.db` (the trusted Settings action "Restore the copy
/// from before the update"; no host function reaches it). Run under `dir`'s lock with no agent
/// open. Returns `false` (changing nothing) when there is no copy.
///
/// The copy is written with SQLite's backup API into a temporary file in `db/` and synced; the
/// live WAL, shared memory and journal are removed (they belong to the database being replaced);
/// the copy is renamed over `harness.db` and the directory synced; only then is the stamp
/// removed, so the next start backs the restored database up again (the copy stays) before
/// Durable opens it. Until the stamp goes, the stamp still names the bundled version: a crash
/// anywhere before that leaves a start that makes no copy, so the pre-update copy is never
/// overwritten by a backup of the database it was meant to replace.
pub fn restore_preupdate_copy(dir: &DataDir) -> Result<bool, BackupError> {
    restore_copy_inner(dir, None)
}

/// Where [`debug_restore_preupdate_stop`] stops, as a crash would.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreStop {
    /// The live WAL, shared memory and journal are removed; the copy is not yet renamed.
    BeforeRename,
    /// The copy is renamed into place and the directory synced; the stamp is still there.
    BeforeStamp,
}

/// Test-only: [`restore_preupdate_copy`] that stops at `stop`, as a crash would.
#[cfg(feature = "test-hooks")]
pub fn debug_restore_preupdate_stop(dir: &DataDir, stop: RestoreStop) -> Result<bool, BackupError> {
    restore_copy_inner(dir, Some(stop))
}

#[cfg(feature = "test-hooks")]
type Stop = Option<RestoreStop>;
#[cfg(not(feature = "test-hooks"))]
type Stop = Option<std::convert::Infallible>;

/// Whether the test hook asks to stop at `at`.
#[cfg(feature = "test-hooks")]
fn stops(stop: Stop, at: RestoreStop) -> bool {
    stop == Some(at)
}

fn restore_copy_inner(dir: &DataDir, stop: Stop) -> Result<bool, BackupError> {
    #[cfg(not(feature = "test-hooks"))]
    let _ = stop;
    let Some(copy) = preupdate_copy(dir.root()) else {
        return Ok(false);
    };
    let db_dir = dir.db_dir();
    remove_prefixed(&db_dir, RESTORE_PREFIX)?;
    let tmp = tempfile::Builder::new()
        .prefix(RESTORE_PREFIX)
        .tempdir_in(&db_dir)
        .map_err(io_err(&db_dir))?;
    let staged = tmp.path().join(HARNESS_DB);
    crate::export::snapshot_db(&copy, &staged)
        .map_err(|e| BackupError::Io(format!("reading the pre-update copy: {e}")))?;
    File::open(&staged)
        .and_then(|f| f.sync_all())
        .map_err(io_err(&staged))?;
    let remove = |name: &str| -> Result<(), BackupError> {
        let p = db_dir.join(name);
        match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_err(&p)(e)),
        }
    };
    // The replaced database's side files first: an old WAL must never be read against the copy.
    for side in ["-wal", "-shm", "-journal"] {
        remove(&format!("{HARNESS_DB}{side}"))?;
    }
    #[cfg(feature = "test-hooks")]
    if stops(stop, RestoreStop::BeforeRename) {
        return Ok(true);
    }
    let live = db_dir.join(HARNESS_DB);
    std::fs::rename(&staged, &live).map_err(io_err(&live))?;
    sync_dir(&db_dir).map_err(io_err(&db_dir))?;
    #[cfg(feature = "test-hooks")]
    if stops(stop, RestoreStop::BeforeStamp) {
        return Ok(true);
    }
    // Last: with the stamp gone, the next start backs the restored database up again.
    remove(STAMP)?;
    sync_dir(&db_dir).map_err(io_err(&db_dir))?;
    Ok(true)
}

/// Opens the data directory `root` (taking its lock) and runs [`restore_preupdate_copy`].
pub fn restore_preupdate_copy_in(root: &Path) -> Result<bool, BackupError> {
    let dir = DataDir::open(root.to_path_buf()).map_err(|e| BackupError::Io(e.to_string()))?;
    restore_preupdate_copy(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_compares_numbers() {
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(is_newer("2.0.0", "1.8.0"));
        assert!(!is_newer("1.8.0", "1.8.0"));
        assert!(!is_newer("1.7.9", "1.8.0"));
        assert!(!is_newer("1.8.1-beta", "1.9.0"));
        assert!(!is_newer("x", "1.8.0"));
    }

    #[test]
    fn versions_are_checked() {
        assert!(valid_version("1.8.0"));
        assert!(valid_version("1.8.0-rc.1+b"));
        assert!(!valid_version(""));
        assert!(!valid_version("../x"));
        assert!(!valid_version(&"1".repeat(65)));
    }
}
