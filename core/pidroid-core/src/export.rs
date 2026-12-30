//! Encrypted export and validated restore (spec §7.4; Global Constraints, "Export format").
//!
//! An export is an `age` passphrase (scrypt) file around a `tar` archive:
//!
//! ```text
//! manifest.json        {"format":4,"createdMs":…,"pidroidCore":"<crate version>",
//!                       "durable":"<Pi Durable version that last opened harness.db>",
//!                       "jsInterface":<u32>,"baseCommit":"<build commit>"}
//!                      (`durable` optional: absent when the data directory had no stamp;
//!                      `jsInterface` and `baseCommit` are the exporting build's JS interface
//!                      version and commit: what the generations below were made on, for the
//!                      reader; a restore reconciles against its own build, not these)
//! db/**.db             a backup-API snapshot of every facade database
//! policy/policy.db     a backup-API snapshot of the policy database
//! vfs/files/**         regular files and directories; symlinks are skipped
//! vfs/extensions/**
//! vfs/inbox/**         the attachments, `inbox/attachments/<conversation id>/…` (format 2)
//! config/instructions.md   the user's instructions, when set (at most 32 KiB)
//! config/skills.json       the skills' review record, when any (at most 1 MiB; crate::skills)
//! config/mcp.json          the MCP servers, when any (at most 2 MiB; crate::mcp); their
//!                          tokens are secrets, so a restored server needs its token again,
//!                          and their read-only auto-allow is not restored
//! config/providers.json    the custom providers, when any (at most 256 KiB;
//!                          crate::providers::custom); their keys are secrets, so a restored
//!                          provider that takes a key needs it again
//! js/overlay/version       the overlay generations (crate::jsbuild::GenerationStore), when the
//! js/overlay/active        device has any: the layout version, the active generation's id (when
//! js/overlay/<id>/…        there is one) and each generation's `meta.json`, `index.json`,
//!                          `files/**` and `parked` reason (parked ones too). Never the bytecode
//!                          cache, the boot watchdog's `boot.json`, `reconcile-*.json` or a
//!                          `pending` marker: those are this device's own state (format 3)
//! js/git/objects/**        Rust's own git store's objects ([`crate::jsbuild::repo::store_dir`]): the
//! js/git/shallow           shipped pack and the installed commits, regular files and directories, and
//!                          its `shallow` file (format 3). A restore under a newer APK needs the old
//!                          base's objects to replay the generations onto the new one. Nothing else of
//!                          the store is exported or restored: its `HEAD` and `config` are Rust's own,
//!                          written again by the restore and at every start
//!                          ([`crate::jsbuild::repo::own_store`]), because gix runs the merge drivers a
//!                          repository's `config` names
//! keys/secrets.json        only when the user asked for keys: every credential, opened from
//!                          `keys/secrets.sealed` ([`SecretStore::exportable`]); format 4
//! ```
//!
//! The `keys/` directory itself (the device key and `secrets.sealed`) and `vfs/workspace` are
//! never exported. A restore adds the archive's credentials under names the device does not
//! have, sealed with its own key; a name the device has keeps its credential.
//! Attachments are part of backups (owner 2026-11-28): format 2 added
//! `vfs/inbox`; format 3 added the overlay generations and the git store (an archive without the store restores
//! with an empty one); format 4 added the keys. Format 3, which released builds write, restores; an older archive is
//! refused (`AGENTS.md`, "Data compatibility").
//!
//! A restore replaces `js/overlay` and `js/git` as directories, in the same swap as the others, so the
//! generations, `active` and the store they replay from arrive together or not at all; the restored `active` is kept as
//! exported. Nothing is compared with the base here: the first start after the restore
//! reconciles the active generation with the installed base when its commit or a base hash
//! differs ([`crate::jsbuild::reconcile`]), replaying its commits onto the installed base. A restored
//! generation starts with no boot count, as `boot.json` is not restored.
//!
//! A restore takes the [parts](Part) the user ticks (`compose`): the directories of the others are
//! not swapped, and `policy.db`, `config/` and `vfs/files`, which hold several parts, are put
//! together in staging from both sides. The device's keys, install id and usage counts always
//! stay.
//!
//! An archive is untrusted input (the restore threat model of Task 17): it may be crafted or
//! tampered with. [`restore`] unpacks it into `<root>/.restore-staging` accepting only regular
//! files and directories under the allowed roots, opens every database read-only in defensive
//! mode and runs `integrity_check`, requires `policy.db` to have exactly this build's schema
//! (version and every `sqlite_schema` row; `db/surfaces.db` too, if present, with its rows
//! within the pin limits), keeps only `always` grants (but none under `/fs/shared`
//! grant: the trees are install state; nor an Allow on an extension's own path that overlaps a Deny
//! dropped with the grants for one chat), keeps of the settings only the default model and the spending
//! limits, and drops pending or
//! undelivered approvals, everything that waits for the user ([`crate::asks`]) and pending extension proposals (installed versions keep their pins,
//! checked against the restored files at each load). Only then does it swap the directories in
//! through `<root>/.replaced`; [`DataDir::open`] rolls back a swap that was interrupted before
//! it committed. Once committed, it empties `ext-staging` (the dropped proposals' files) and
//! `backups/` (the pre-update copy of the replaced data, [`crate::backup`]). The restored `db/`
//! gets the archive's Durable stamp and a restored-export marker. `keys/` and `backups/` are
//! never exported; the device's keys are never replaced. [`inspect_archive`] runs the same checks without changing anything, so the trusted
//! UI can show the grants a restore would bring back before the user confirms. Both hash the
//! archive file as they read it; [`restore`] goes ahead only if the digest equals the one the
//! user confirmed ([`RestoreConfirm::Digest`]), so a file replaced or changed since the
//! inspection is refused.

mod compose;

pub use compose::{Part, Parts};

/// Every part.
pub fn all_parts() -> Parts {
    Part::ALL.into_iter().collect()
}

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use age::secrecy::SecretString;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;
use zeroize::Zeroizing;

use crate::broker::capability::Defaults;
use crate::broker::{validate_spec, Broker, Clock, Grant, GrantScope, GrantSpec, SystemClock};
use crate::datadir::{
    roll_back_restore, sync_dir, DataDir, DataDirError, CONFIG, EXPORT_STAGING_PREFIX, EXT_STAGING,
    INSTRUCTIONS, MAX_INSTRUCTIONS_BYTES, MCP_CONFIG, PROVIDERS_CONFIG, REPLACED, REPLACED_DONE,
    RESTORE_STAGING, SKILLS_RECORD,
};
use crate::disk_space::{Claim, DiskSpace};
use crate::ext::bundle::locked;
use crate::gateway::BudgetLimits;
use crate::jsbuild::packages::{tarball_in, LOCK_FILE};
use crate::mcp::config::MAX_CONFIG_BYTES;
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyStore};
use crate::providers::custom::MAX_CONFIG_BYTES as MAX_PROVIDERS_BYTES;
use crate::secrets::{self, SecretCipher, SecretError, SecretStore, MAX_BACKUP_BYTES};
use crate::skills::MAX_RECORD_BYTES;

/// The archive format this build writes.
pub const FORMAT: u64 = 4;
/// The format 2.0.0 writes, the oldest this build restores; it holds no keys.
pub const RELEASE_2_0_0: u64 = 3;
/// The conversations' database, as an archive names it.
const HARNESS_DB: &str = "db/harness.db";
/// The user's credentials, in an export that includes them ([`SecretStore::exportable`]).
const KEYS_MEMBER: &str = "keys/secrets.json";
const MANIFEST: &str = "manifest.json";
const POLICY_DB: &str = "policy/policy.db";
const SURFACES_DB: &str = "db/surfaces.db";
/// The overlay generations' directory in the archive (and under the data directory).
const OVERLAY_DIR: &str = "js/overlay";
/// Rust's git store in the archive (and under the data directory): [`crate::jsbuild::repo::store_dir`].
const STORE_DIR: &str = "js/git";
/// The VFS mounts that are exported.
const VFS_EXPORTED: [&str; 3] = ["vfs/files", "vfs/extensions", "vfs/inbox"];
/// How long a snapshot waits between tries while its database is busy.
const BUSY_PAUSE: Duration = Duration::from_millis(20);
/// How long a snapshot keeps retrying a busy database before the export fails.
const BUSY_DEADLINE: Duration = Duration::from_secs(30);
/// The scrypt work factor (`log2 N`) every export uses: N = 2^18, 256 MiB, about a second.
/// Fixed rather than age's per-machine calibration, so an export always stays within
/// [`MAX_WORK_FACTOR`] and the user's own backup is never refused.
const EXPORT_WORK_FACTOR: u8 = 18;
/// The largest work factor a restore accepts: N = 2^20, 1 GiB and a few seconds. It bounds what
/// a crafted archive can cost (age's own cap is its calibration + 4, about 16 s and up to 16×
/// the memory).
const MAX_WORK_FACTOR: u8 = 20;
const _: () = assert!(EXPORT_WORK_FACTOR <= MAX_WORK_FACTOR);

/// Test-only override of [`EXPORT_WORK_FACTOR`]; 0 keeps it.
static TEST_WORK_FACTOR: AtomicU8 = AtomicU8::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSummary {
    /// The databases in the archive (`db/harness.db`, `policy/policy.db`, …).
    pub databases: Vec<String>,
    /// Regular files under `vfs/files`, `vfs/extensions` and `vfs/inbox`.
    pub files: u64,
    /// Size of the archive written.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RestoreSummary {
    pub databases: Vec<String>,
    /// The files of the virtual file system.
    pub files: u64,
    /// Those of them in `vfs/files`, the skills' own apart: what the Files part brings back.
    pub user_files: u64,
    /// The archive holds conversations (`db/harness.db`).
    pub conversations: bool,
    /// The user's skills' directory names, sorted.
    pub skills: Vec<String>,
    /// The archive holds changes to PiDroid itself (overlay generations).
    pub overlay: bool,
    pub instructions: bool,
    /// Custom providers and MCP servers.
    pub providers: u32,
    pub mcp_servers: u32,
    /// The default model as `<provider>/<model>`.
    pub default_model: Option<String>,
    /// The spending limits a restore of the backup's settings leaves in force.
    pub limits: BudgetLimits,
    /// The `always` grants the restore brings back (none under `/fs/shared`, and no Allow on an
    /// extension's own path that overlaps a dropped Deny); every other grant is dropped. Pin
    /// checks arrive with pins (Phase 2).
    pub grants_restored: Vec<Grant>,
    /// Lowercase hex SHA-256 of every byte of the archive file that was read (all of it).
    pub digest: String,
    /// The names of the credentials the backup holds, sorted; never a value.
    pub keys: Vec<String>,
    /// The installed extension versions the restore brings back, by name then install order
    /// (plan 2a ruling M4: the confirmation lists them, so the user sees extension code coming
    /// back). Each row was checked ([`crate::ext::store::check_row`]): name and version are
    /// valid, so plain text.
    pub extensions: Vec<RestoredExtension>,
    /// The Pi Durable version that last opened the archive's `harness.db` (its manifest's
    /// `durable`, when valid): [`restore`] writes it as the restored data's stamp.
    pub durable: Option<String>,
}

/// One installed extension version in a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredExtension {
    pub name: String,
    pub version: String,
    /// It is the name's active version (it loads after the restore); otherwise it is off.
    pub active: bool,
}

/// The trusted UI's "replace all data" answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreConfirm {
    /// The [`RestoreSummary::digest`] of the inspection the user saw. [`restore`] refuses an
    /// archive whose bytes no longer have it ([`ExportError::ArchiveChanged`]).
    Digest(String),
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("data directory is locked")]
    Locked,
    #[error("wrong passphrase")]
    BadPassphrase,
    #[error("corrupt archive: {0}")]
    Corrupt(String),
    #[error("unsafe archive: {0}")]
    UnsafeArchive(String),
    #[error("archive format {0}, which this build does not read")]
    UnsupportedFormat(u32),
    #[error("io: {0}")]
    Io(String),
    /// This device's credentials could not be read for an export.
    #[error("keys: {0}")]
    ExportKeys(String),
    /// This device's credentials could not be opened for a restore to add to.
    #[error("keys: {0}")]
    RestoreKeys(String),
    /// The restore committed, and then the credentials could not be moved in.
    #[error("keys not added: {0}")]
    KeysNotAdded(String),
    /// A restore was asked for no part.
    #[error("nothing to restore")]
    NothingSelected,
    /// The device's data for a part that stays cannot be read.
    #[error("keeping {}: {what}", part.as_str())]
    Keep { part: Part, what: String },
    /// The device's `policy.db`, which a restore takes rows from, cannot be read.
    #[error("keeping the records: {0}")]
    KeepRecords(String),
    #[error("no space left")]
    NoSpace,
    #[error("the archive changed after it was checked")]
    ArchiveChanged,
    /// The archive's `harness.db` was last opened by a newer Pi Durable than this build's.
    #[error("the archive's data was saved by Pi Durable {0}, newer than this build's")]
    NewerDurable(String),
    /// A generation of PiDroid's own code edits is over the overlay size caps, so it cannot be backed up whole.
    #[error("generation {generation} of the code edits is over the size caps: {why}")]
    OverlayTooLarge { generation: u64, why: String },
}

impl ExportError {
    /// The error as the trusted UI shows it to the user (the `Display` text is for logs).
    pub fn user_message(&self) -> String {
        match self {
            Self::Locked => "PiDroid is still using its data. Close it and try again.".into(),
            Self::BadPassphrase => "The passphrase is wrong.".into(),
            Self::Corrupt(_) => "This file is not a PiDroid backup, or it is damaged.".into(),
            Self::UnsafeArchive(_) => {
                "This backup contains entries PiDroid will not restore.".into()
            }
            Self::UnsupportedFormat(n) => {
                format!("This backup was made by a different version of PiDroid (format {n}).")
            }
            Self::Io(e) => format!("The file could not be read or written ({e})."),
            Self::ExportKeys(_) => "PiDroid could not read your keys, so no backup was made. \
                 You can export without them."
                .into(),
            Self::RestoreKeys(_) => "PiDroid could not open the keys on this device, so nothing \
                 was changed. Clear PiDroid's storage (Android Settings → Apps → PiDroid → \
                 Storage & cache → Clear storage), then restore again."
                .into(),
            Self::NothingSelected => "Tick at least one part to restore.".into(),
            Self::Keep { part, .. } => format!(
                "PiDroid could not read this device's {}, so nothing was changed.",
                part.as_str()
            ),
            Self::KeepRecords(_) => "PiDroid could not read this device's records, so nothing \
                 was changed."
                .into(),
            Self::NoSpace => "There is not enough free space to restore, so nothing was changed. \
                 Free some space and restore again."
                .into(),
            Self::KeysNotAdded(_) => "Your data was restored, but the keys were not added. \
                 Restore again to add them."
                .into(),
            Self::ArchiveChanged => {
                "The backup file changed after it was checked. Check it again.".into()
            }
            Self::NewerDurable(_) => {
                "This backup was made by a newer version of PiDroid. Update PiDroid, then \
                 restore it."
                    .into()
            }
            Self::OverlayTooLarge { .. } => "PiDroid could not make the backup: your edits to \
                 PiDroid's own code are larger than a backup can hold."
                .into(),
        }
    }
}

impl From<DataDirError> for ExportError {
    fn from(e: DataDirError) -> Self {
        match e {
            DataDirError::Locked => Self::Locked,
            DataDirError::Io(e) => Self::Io(e),
        }
    }
}

fn io_err(what: &Path) -> impl Fn(io::Error) -> ExportError + '_ {
    move |e| ExportError::Io(format!("{}: {e}", what.display()))
}

fn corrupt(e: impl std::fmt::Display) -> ExportError {
    ExportError::Corrupt(e.to_string())
}

/// An error reading the decrypted stream: bad or missing data is a corrupt archive, anything
/// else (a full disk, say) is I/O.
fn read_err(e: io::Error) -> ExportError {
    match e.kind() {
        io::ErrorKind::StorageFull => ExportError::NoSpace,
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => corrupt(e),
        _ => ExportError::Io(e.to_string()),
    }
}

fn age_err(e: age::DecryptError) -> ExportError {
    match e {
        age::DecryptError::DecryptionFailed | age::DecryptError::KeyDecryptionFailed => {
            ExportError::BadPassphrase
        }
        age::DecryptError::NoMatchingKeys => corrupt("not a passphrase-encrypted archive"),
        age::DecryptError::Io(e) => read_err(e),
        e => corrupt(e),
    }
}

/// Removes a directory when dropped (unless disarmed). For restore's fixed-name staging
/// directory, which must survive a test-hook stop; random-named ones use `tempfile`.
struct RemoveOnDrop(Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// Test-only: export with scrypt work factor `2^log_n` (`None`: [`EXPORT_WORK_FACTOR`]), so
/// tests stay fast. Process-wide.
#[cfg(feature = "test-hooks")]
pub fn debug_set_work_factor(log_n: Option<u8>) {
    TEST_WORK_FACTOR.store(log_n.unwrap_or(0), Ordering::Relaxed);
}

/// Exports the data directory `root`, taking its lock (it fails with [`ExportError::Locked`]
/// while an agent runs there; use [`Agent::export`](crate::agent::Agent::export) then).
pub fn export_dir(root: &Path, out: &Path, passphrase: &str) -> Result<ExportSummary, ExportError> {
    let dir = Arc::new(DataDir::open(root.to_path_buf())?);
    // Opening creates policy.db in a fresh directory, so there is always one to export.
    let policy =
        PolicyStore::in_data_dir(dir.clone()).map_err(|e| ExportError::Io(e.to_string()))?;
    let summary = export_locked(&dir, out, passphrase, None)?;
    record_export(&policy);
    Ok(summary)
}

pub(crate) fn record_export(policy: &PolicyStore) {
    policy.record(AuditEvent {
        ext: None,
        kind: AuditKind::Export,
    });
}

/// Writes the archive of the open data directory `dir` to `out`. Databases are copied with the
/// SQLite backup API, so the agent may keep writing meanwhile. On failure `out` is removed.
pub(crate) fn export_locked(
    dir: &DataDir,
    out: &Path,
    passphrase: &str,
    keys: Option<&[u8]>,
) -> Result<ExportSummary, ExportError> {
    // `.export-<random>`, created 0700; removed when `snapshots` drops.
    let snapshots = private_dir(EXPORT_STAGING_PREFIX)
        .tempdir_in(dir.root())
        .map_err(|e| ExportError::Io(format!("creating the export staging directory: {e}")))?;
    let res = write_archive(dir, snapshots.path(), out, passphrase, keys);
    if res.is_err() {
        let _ = std::fs::remove_file(out);
    }
    res
}

fn write_archive(
    dir: &DataDir,
    snapshots: &Path,
    out: &Path,
    passphrase: &str,
    keys: Option<&[u8]>,
) -> Result<ExportSummary, ExportError> {
    let root = dir.root();
    // Snapshot every database first, then write the archive from the snapshots.
    let mut databases = vec![];
    let restore_leftover = format!("db/{}", crate::backup::RESTORE_PREFIX);
    walk(&root.join("db"), "db", &mut |_, rel, is_dir| {
        // A crashed restore's staging copy is never part of the user's data.
        if !is_dir && rel.ends_with(".db") && !rel.starts_with(&restore_leftover) {
            databases.push(rel.to_string());
        }
        Ok(())
    })?;
    databases.push(POLICY_DB.to_string());
    for rel in &databases {
        let dst = snapshots.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        snapshot_db(&root.join(rel), &dst)
            .map_err(|e| ExportError::Io(format!("snapshot of {rel}: {e}")))?;
        if rel == POLICY_DB {
            crate::ui::drafts::leave_out(&dst)
                .map_err(|e| ExportError::Io(format!("leaving out drafts: {e}")))?;
            crate::asks::leave_out(&dst)
                .map_err(|e| ExportError::Io(format!("leaving out dialogs and answers: {e}")))?;
        }
    }

    let file = File::create(out).map_err(io_err(out))?;
    let mut recipient = age::scrypt::Recipient::new(SecretString::from(passphrase.to_owned()));
    recipient.set_work_factor(match TEST_WORK_FACTOR.load(Ordering::Relaxed) {
        0 => EXPORT_WORK_FACTOR,
        log_n => log_n,
    });
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .map_err(|e| ExportError::Io(e.to_string()))?;
    let stream = encryptor
        .wrap_output(BufWriter::new(file))
        .map_err(io_err(out))?;
    let mut tar = tar::Builder::new(stream);
    tar.follow_symlinks(false);
    let tar_err = io_err(out);

    let created_ms = SystemClock.now_ms();
    let mut manifest = json!({
        "format": FORMAT,
        "createdMs": created_ms,
        "pidroidCore": env!("CARGO_PKG_VERSION"),
    });
    // The Durable version that last opened `harness.db` (its stamp), so a restore knows how old
    // the archive's database is (crate::backup). An optional field: format 2 still.
    if let Some(durable) = crate::backup::current_stamp(&root.join("db")) {
        manifest["durable"] = Value::String(durable);
    }
    // What the generations were made on, for a reader of the archive.
    manifest["jsInterface"] = json!(pidroid_runtime::bundle::INTERFACE_VERSION);
    manifest["baseCommit"] = json!(crate::ui::debug_info::GIT_COMMIT);
    let manifest = manifest.to_string();
    append(
        &mut tar,
        MANIFEST,
        Some((manifest.as_bytes(), manifest.len() as u64)),
    )
    .map_err(&tar_err)?;
    for rel in &databases {
        let path = snapshots.join(rel);
        let f = File::open(&path).map_err(io_err(&path))?;
        let len = f.metadata().map_err(io_err(&path))?.len();
        append(&mut tar, rel, Some((f, len))).map_err(&tar_err)?;
    }
    let mut files = 0;
    for mount in VFS_EXPORTED {
        append(&mut tar, mount, None::<(&[u8], u64)>).map_err(&tar_err)?;
        walk(&root.join(mount), mount, &mut |path, rel, is_dir| {
            if is_dir {
                return append(&mut tar, rel, None::<(&[u8], u64)>).map_err(&tar_err);
            }
            let f = File::open(path).map_err(io_err(path))?;
            let len = f.metadata().map_err(io_err(path))?.len();
            files += 1;
            append(&mut tar, rel, Some((f, len))).map_err(&tar_err)
        })?;
    }
    append_packages(&mut tar, root, &snapshots.join(POLICY_DB), &tar_err)?;
    let mut js_dir = false;
    append_overlay(&mut tar, root, &mut js_dir, &tar_err)?;
    append_store(&mut tar, root, &mut js_dir, &tar_err)?;
    // The user's instructions: replaced atomically, so the file read is one whole version. One
    // over the cap (changed outside PiDroid) is exported cut, as the agent sees it and as a
    // restore accepts it.
    let path = root.join(INSTRUCTIONS);
    let mut config = vec![];
    match exported_instructions(&path) {
        Ok(Some(bytes)) => config.push((INSTRUCTIONS, bytes)),
        Ok(None) => {}
        Err(e) => return Err(io_err(&path)(e)),
    }
    // The skills' review record, as the pins in `policy.db` are (plan 2d F3): also replaced
    // atomically. One over the cap (changed outside PiDroid) is left out: its skills then
    // restore as Needs review.
    let path = root.join(SKILLS_RECORD);
    match exported_record(&path, MAX_RECORD_BYTES) {
        Ok(Some(bytes)) => config.push((SKILLS_RECORD, bytes)),
        Ok(None) => {}
        Err(e) => return Err(io_err(&path)(e)),
    }
    // The MCP servers (plan 2e decision 1), replaced atomically too; their tokens are secrets
    // and stay behind. One over the cap (changed outside PiDroid) is left out.
    let path = root.join(MCP_CONFIG);
    match exported_record(&path, MAX_CONFIG_BYTES) {
        Ok(Some(bytes)) => config.push((MCP_CONFIG, bytes)),
        Ok(None) => {}
        Err(e) => return Err(io_err(&path)(e)),
    }
    // The custom providers, as the MCP servers: their keys are secrets and stay behind.
    let path = root.join(PROVIDERS_CONFIG);
    match exported_record(&path, MAX_PROVIDERS_BYTES) {
        Ok(Some(bytes)) => config.push((PROVIDERS_CONFIG, bytes)),
        Ok(None) => {}
        Err(e) => return Err(io_err(&path)(e)),
    }
    if !config.is_empty() {
        append(&mut tar, CONFIG, None::<(&[u8], u64)>).map_err(&tar_err)?;
    }
    for (rel, bytes) in config {
        let len = bytes.len() as u64;
        append(&mut tar, rel, Some((&bytes[..], len))).map_err(&tar_err)?;
    }
    if let Some(keys) = keys {
        if keys.len() > MAX_BACKUP_BYTES {
            return Err(ExportError::ExportKeys("too many to back up".into()));
        }
        append(&mut tar, KEYS_MEMBER, Some((keys, keys.len() as u64))).map_err(&tar_err)?;
    }
    let stream = tar.into_inner().map_err(&tar_err)?;
    let mut writer = stream.finish().map_err(&tar_err)?;
    writer.flush().map_err(&tar_err)?;
    let file = writer.into_inner().map_err(|e| tar_err(e.into_error()))?;
    file.sync_all().map_err(&tar_err)?;
    let bytes = file.metadata().map_err(&tar_err)?.len();
    Ok(ExportSummary {
        databases,
        files,
        bytes,
    })
}

/// Appends the compressed file of every package an installed version is built with (`packages/<sha512 hex>.tgz`), so a
/// restore rebuilds it with no network. One that cannot be found is logged and left out: it is downloaded when the user
/// next turns that version on.
fn append_packages<W: Write>(
    tar: &mut tar::Builder<W>,
    root: &Path,
    policy: &Path,
    tar_err: &dyn Fn(io::Error) -> ExportError,
) -> Result<(), ExportError> {
    let read =
        |e: rusqlite::Error| ExportError::Io(format!("reading the installed extensions: {e}"));
    let db = Connection::open(policy).map_err(read)?;
    let mut stmt = db
        .prepare("SELECT name, version FROM extensions WHERE bundled = 1 ORDER BY name, seq")
        .map_err(read)?;
    let versions = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(read)?;
    let mut done = BTreeSet::new();
    for (name, version) in versions {
        let folder = root.join("vfs/extensions").join(&name).join(&version);
        let files = ["package.json", LOCK_FILE]
            .iter()
            .filter_map(|file| Some(((*file).to_owned(), std::fs::read(folder.join(file)).ok()?)))
            .collect();
        let lock = match locked(&files) {
            Ok(Some((_, lock))) => lock,
            Ok(None) => continue,
            Err(e) => {
                log::warn!(target: "pidroid::export", "packages of {name} {version} left out: {e}");
                continue;
            }
        };
        for entry in lock.entries() {
            let hex = entry.integrity.hex();
            if done.contains(&hex) {
                continue;
            }
            let found = tarball_in(&root.join("packages"), &entry.integrity);
            let Some(file) = found.and_then(|path| File::open(path).ok()) else {
                log::warn!(target: "pidroid::export", "{}@{} is not stored; left out", entry.name, entry.version);
                continue;
            };
            let len = file.metadata().map_err(tar_err)?.len();
            append(tar, &format!("packages/{hex}.tgz"), Some((file, len))).map_err(tar_err)?;
            done.insert(hex);
        }
    }
    Ok(())
}

/// Room for the restored package `rel` of `size` bytes, leaving the reserve free.
fn room(disk: &DiskSpace, at: &Path, rel: &str, size: u64) -> Result<Claim, ExportError> {
    disk.claim(at, size).map_err(|e| match e.kind() {
        io::ErrorKind::StorageFull => ExportError::NoSpace,
        _ => ExportError::Io(format!("making room for {rel}: {e}")),
    })
}

/// Appends the overlay generations ([`OVERLAY_DIR`]): the layout version, `active`, and for each generation the files
/// its store lists (never a `pending` marker, never the device's own `boot.json`, cache or reconcile records).
/// Nothing is written when the device has no generation. A generation over the overlay caps refuses the export.
fn append_overlay<W: Write>(
    tar: &mut tar::Builder<W>,
    root: &Path,
    js_dir: &mut bool,
    tar_err: &dyn Fn(io::Error) -> ExportError,
) -> Result<(), ExportError> {
    use crate::jsbuild::generations::{BackupError, GenerationStore};
    let Some(store) = GenerationStore::peek(root) else {
        return Ok(());
    };
    let set = store.for_backup().map_err(|e| match e {
        BackupError::Io(e) => io_err(store.dir())(e),
        BackupError::TooLarge { generation, why } => {
            ExportError::OverlayTooLarge { generation, why }
        }
    })?;
    if set.ids.is_empty() {
        return Ok(());
    }
    let dir = store.dir();
    let version = std::fs::read(dir.join("version")).map_err(io_err(dir))?;
    append_js_dir(tar, js_dir, tar_err)?;
    append(tar, OVERLAY_DIR, None::<(&[u8], u64)>).map_err(tar_err)?;
    let version_rel = format!("{OVERLAY_DIR}/version");
    let len = version.len() as u64;
    append(tar, &version_rel, Some((&version[..], len))).map_err(tar_err)?;
    // `active` last among the layout files, as the store writes it; the archive is read whole either way.
    for id in &set.ids {
        let gen_rel = format!("{OVERLAY_DIR}/{id}");
        append(tar, &gen_rel, None::<(&[u8], u64)>).map_err(tar_err)?;
        walk(
            &store.generation_dir(*id),
            &gen_rel,
            &mut |path, rel, is_dir| {
                // Only the names the store owns: what a restore accepts (`check_entry`), so a leftover temp file of a
                // crashed park (`parked.tmp`) or a `pending` marker never makes a backup that cannot be restored.
                let own = match rel.strip_prefix(&gen_rel).and_then(|r| r.strip_prefix('/')) {
                    Some("meta.json" | "index.json" | "parked" | "files") => true,
                    Some(r) => r.starts_with("files/"),
                    None => false,
                };
                if !own {
                    return Ok(());
                }
                if is_dir {
                    return append(tar, rel, None::<(&[u8], u64)>).map_err(tar_err);
                }
                let f = File::open(path).map_err(io_err(path))?;
                let len = f.metadata().map_err(io_err(path))?.len();
                append(tar, rel, Some((f, len))).map_err(tar_err)
            },
        )?;
    }
    if let Some(active) = set.active {
        let bytes = active.to_string();
        let len = bytes.len() as u64;
        append(
            tar,
            &format!("{OVERLAY_DIR}/active"),
            Some((bytes.as_bytes(), len)),
        )
        .map_err(tar_err)?;
    }
    Ok(())
}

/// Checks the store a backup brought, unpacked at `<staging>/js/git` (only its `objects/` and `shallow`): when it holds
/// anything, it gets Rust's own `HEAD` and `config` ([`crate::jsbuild::repo::own_store`]) and must then open as a plain
/// repository (git directory and object directories real, no alternates). An absent or empty one is fine.
fn check_store(staging: &Path) -> Result<(), ExportError> {
    let dir = crate::jsbuild::repo::store_dir(staging);
    match std::fs::read_dir(&dir) {
        Ok(mut entries) => {
            if entries.next().is_none() {
                return Ok(());
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_err(&dir)(e)),
    }
    crate::jsbuild::repo::own_store(&dir).map_err(io_err(&dir))?;
    crate::jsbuild::git::open_isolated(&dir)
        .map(drop)
        .map_err(|e| corrupt(format!("{STORE_DIR}: {e}")))
}

/// Appends the `js` directory entry once, whichever of the overlay and the store comes first.
fn append_js_dir<W: Write>(
    tar: &mut tar::Builder<W>,
    written: &mut bool,
    tar_err: &dyn Fn(io::Error) -> ExportError,
) -> Result<(), ExportError> {
    if !*written {
        append(tar, "js", None::<(&[u8], u64)>).map_err(tar_err)?;
        *written = true;
    }
    Ok(())
}

/// Appends Rust's git store ([`STORE_DIR`]): its `objects/` directory (every regular file and directory; a symlink
/// is skipped, as everywhere) and its `shallow` file. Nothing is written when the device has no store yet.
fn append_store<W: Write>(
    tar: &mut tar::Builder<W>,
    root: &Path,
    js_dir: &mut bool,
    tar_err: &dyn Fn(io::Error) -> ExportError,
) -> Result<(), ExportError> {
    let dir = crate::jsbuild::repo::store_dir(root);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    append_js_dir(tar, js_dir, tar_err)?;
    append(tar, STORE_DIR, None::<(&[u8], u64)>).map_err(tar_err)?;
    let shallow = dir.join("shallow");
    if std::fs::symlink_metadata(&shallow).is_ok_and(|m| m.is_file()) {
        let f = File::open(&shallow).map_err(io_err(&shallow))?;
        let len = f.metadata().map_err(io_err(&shallow))?.len();
        append(tar, &format!("{STORE_DIR}/shallow"), Some((f, len))).map_err(tar_err)?;
    }
    let objects = dir.join("objects");
    if !std::fs::symlink_metadata(&objects).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    let objects_rel = format!("{STORE_DIR}/objects");
    append(tar, &objects_rel, None::<(&[u8], u64)>).map_err(tar_err)?;
    walk(&objects, &objects_rel, &mut |path, rel, is_dir| {
        if is_dir {
            return append(tar, rel, None::<(&[u8], u64)>).map_err(tar_err);
        }
        // The store is read while the app may be writing it: a temporary file that is renamed or removed between the
        // walk and the open is not part of the store.
        let f = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io_err(path)(e)),
        };
        let len = f.metadata().map_err(io_err(path))?.len();
        append(tar, rel, Some((f, len))).map_err(tar_err)
    })
}

/// The bytes to archive for the instructions file at `path`: `None` when it is absent, the
/// file as is up to [`MAX_INSTRUCTIONS_BYTES`], or else its text (invalid UTF-8 replaced) cut
/// on a character boundary to at most that many bytes, with a warning logged.
fn exported_instructions(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    f.take(2 * MAX_INSTRUCTIONS_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() <= MAX_INSTRUCTIONS_BYTES {
        return Ok(Some(bytes));
    }
    log::warn!(
        target: "pidroid::export",
        "instructions over the cap (at least {} bytes) exported cut to 32 KiB",
        bytes.len()
    );
    let text = String::from_utf8_lossy(&bytes);
    let mut end = MAX_INSTRUCTIONS_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(Some(text.as_bytes()[..end].to_vec()))
}

/// The bytes to archive for the config record at `path` (the skills' record, the MCP servers,
/// the custom providers): `None` when it is absent or over `max` bytes (a warning logged).
fn exported_record(path: &Path, max: usize) -> io::Result<Option<Vec<u8>>> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        log::warn!(
            target: "pidroid::export",
            "{} is over {max} bytes; not exported",
            path.display()
        );
        return Ok(None);
    }
    Ok(Some(bytes))
}

/// Appends a directory (`data` is `None`) or a regular file of exactly `len` bytes, with fixed
/// modes and no timestamps. A file that shrinks while it is read is padded with zeros and one
/// that grows is cut at `len`, so the archive stays well formed.
fn append<W: Write, R: Read>(
    tar: &mut tar::Builder<W>,
    rel: &str,
    data: Option<(R, u64)>,
) -> io::Result<()> {
    let mut h = tar::Header::new_gnu();
    h.set_mtime(0);
    match data {
        None => {
            h.set_entry_type(tar::EntryType::Directory);
            h.set_mode(0o755);
            h.set_size(0);
            tar.append_data(&mut h, rel, io::empty())
        }
        Some((r, len)) => {
            h.set_entry_type(tar::EntryType::Regular);
            h.set_mode(0o644);
            h.set_size(len);
            tar.append_data(&mut h, rel, r.take(len).chain(io::repeat(0)).take(len))
        }
    }
}

/// Calls `f(path, rel, is_dir)` for every directory and regular file below `dir` (whose
/// archive path is `rel`), parents first, in name order. Symlinks below `dir` are never
/// followed (entry types come from `lstat`) and, like other file types, are skipped; a missing
/// `dir` holds nothing.
fn walk(
    dir: &Path,
    rel: &str,
    f: &mut dyn FnMut(&Path, &str, bool) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let mut entries = WalkDir::new(dir)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();
    while let Some(e) = entries.next() {
        let e = match e {
            Ok(e) => e,
            Err(e)
                if e.depth() == 0
                    && e.io_error().map(io::Error::kind) == Some(io::ErrorKind::NotFound) =>
            {
                return Ok(())
            }
            Err(e) => return Err(walk_err(dir, e)),
        };
        let path = e.path();
        let t = e.file_type();
        // Names below `dir` were each checked on the way down, so only the last can fail.
        let Some(sub) = path.strip_prefix(dir).ok().and_then(Path::to_str) else {
            log::warn!(target: "pidroid::export", "skipping non-UTF-8 name {path:?}");
            if t.is_dir() {
                entries.skip_current_dir();
            }
            continue;
        };
        let child = format!("{rel}/{sub}");
        if t.is_dir() {
            f(path, &child, true)?;
        } else if t.is_file() {
            f(path, &child, false)?;
        }
    }
    Ok(())
}

/// A walk error as [`ExportError::Io`], naming the path it concerns.
fn walk_err(dir: &Path, e: walkdir::Error) -> ExportError {
    let path = e.path().unwrap_or(dir).to_path_buf();
    let e = e
        .into_io_error()
        .unwrap_or_else(|| io::Error::other("filesystem loop"));
    ExportError::Io(format!("{}: {e}", path.display()))
}

/// Copies the database at `src` to a new file `dst` in one backup step (a consistent snapshot,
/// even while another connection writes), in rollback-journal mode.
pub(crate) fn snapshot_db(src: &Path, dst: &Path) -> Result<(), String> {
    let e = |e: rusqlite::Error| e.to_string();
    let from = Connection::open_with_flags(
        src,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(e)?;
    let mut to = Connection::open(dst).map_err(e)?;
    {
        let backup = Backup::new(&from, &mut to).map_err(e)?;
        let deadline = std::time::Instant::now() + BUSY_DEADLINE;
        while backup.step(-1).map_err(e)? != StepResult::Done {
            if std::time::Instant::now() > deadline {
                return Err(format!("still busy after {BUSY_DEADLINE:?}"));
            }
            std::thread::sleep(BUSY_PAUSE);
        }
    }
    // The copy holds the source's schema; nothing in it may run with trust.
    to.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(e)?;
    to.execute_batch("PRAGMA trusted_schema=OFF").map_err(e)?;
    to.query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(()))
        .map_err(e)?;
    Ok(())
}

/// Checks `archive` as [`restore`] would and returns what it would restore, changing nothing.
/// It unpacks into a private (0700) temporary directory in the OS temp dir ([`private_staging`]),
/// removed before it returns; never beside the archive, where others could read the decrypted
/// data.
pub fn inspect_archive(archive: &Path, passphrase: &str) -> Result<RestoreSummary, ExportError> {
    let staging = private_staging()?;
    let (summary, policy, _keys) = stage(archive, passphrase, staging.path())?;
    drop(policy);
    Ok(summary)
}

/// A fresh directory only its owner can enter (0700), so every file staged in it is private
/// whatever mode the archive gives it. Removed when dropped.
fn private_staging() -> Result<tempfile::TempDir, ExportError> {
    private_dir("pidroid-inspect-")
        .tempdir()
        .map_err(|e| ExportError::Io(format!("creating a private staging directory: {e}")))
}

/// A builder for a directory named `<prefix><random>` that is created with mode 0700 in the
/// `mkdir` call itself, so there is no moment when others could open it.
fn private_dir(prefix: &str) -> tempfile::Builder<'_, 'static> {
    let mut b = tempfile::Builder::new();
    b.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        b.permissions(std::fs::Permissions::from_mode(0o700));
    }
    b
}

/// Replaces the data in `root` with `archive`'s, after checking it (see the module docs).
/// Takes the lock: fails with [`ExportError::Locked`] while an agent runs there. Any failure
/// leaves the data as it was; `keys/` is not touched. `vfs/inbox` is replaced by the
/// archive's; `vfs/workspace` is emptied. An archive holding keys is refused
/// ([`restore_with_keys`] takes those).
pub fn restore(
    root: &Path,
    archive: &Path,
    passphrase: &str,
    confirm: RestoreConfirm,
) -> Result<RestoreSummary, ExportError> {
    restore_inner(
        root,
        archive,
        passphrase,
        &confirm,
        &all_parts(),
        None,
        None,
    )
}

/// Opens the device's cipher; called only for an archive that holds keys.
pub type OpenCipher<'a> = &'a dyn Fn() -> Result<Arc<dyn SecretCipher>, SecretError>;

/// [`restore`], which also adds the archive's credentials under names the device does not
/// have, sealed with the cipher `open_cipher` gives.
pub fn restore_with_keys(
    root: &Path,
    archive: &Path,
    passphrase: &str,
    confirm: RestoreConfirm,
    parts: &Parts,
    open_cipher: OpenCipher,
) -> Result<RestoreSummary, ExportError> {
    restore_inner(
        root,
        archive,
        passphrase,
        &confirm,
        parts,
        Some(open_cipher),
        None,
    )
}

/// Test-only: [`restore`] that stops, as a crash would, right after its `moves`-th directory
/// move, leaving `.replaced` and `.restore-staging` for the next [`DataDir::open`] to roll back.
#[cfg(feature = "test-hooks")]
pub fn debug_restore_interrupted(
    root: &Path,
    archive: &Path,
    passphrase: &str,
    confirm: RestoreConfirm,
    parts: &Parts,
    moves: usize,
) -> Result<RestoreSummary, ExportError> {
    restore_inner(
        root,
        archive,
        passphrase,
        &confirm,
        parts,
        None,
        Some(moves),
    )
}

fn restore_inner(
    root: &Path,
    archive: &Path,
    passphrase: &str,
    confirm: &RestoreConfirm,
    parts: &Parts,
    open_cipher: Option<OpenCipher>,
    stop_after: Option<usize>,
) -> Result<RestoreSummary, ExportError> {
    if parts.is_empty() {
        return Err(ExportError::NothingSelected);
    }
    let has = |p: Part| parts.contains(&p);
    // 1. The lock (opening also rolls back an interrupted restore).
    let dir = DataDir::open(root.to_path_buf())?;
    let staging = root.join(RESTORE_STAGING);
    let mut cleanup = RemoveOnDrop(Some(staging.clone()));
    // 2, 3. Unpack and check.
    let (mut summary, policy, mut keys) = stage(archive, passphrase, &staging)?;
    if !has(Part::Keys) {
        keys.clear();
    }
    // The bytes just unpacked and checked must be the ones the user saw inspected; on a
    // mismatch `cleanup` removes the staging directory and nothing was moved.
    let RestoreConfirm::Digest(confirmed) = confirm;
    if summary.digest != *confirmed {
        return Err(ExportError::ArchiveChanged);
    }
    // `compose::policy_db` drops these: they were made with the backup's conversations.
    if !has(Part::Conversations) {
        compose::drop_unmatched(&mut summary.grants_restored);
    }
    // `policy.db`, `config` and `vfs/files` take from both sides. The device's policy
    // database is brought to this build's schema first.
    drop(policy);
    let device_policy = staging.join("device-policy.db");
    PolicyStore::open(&dir.policy_db()).map_err(|e| compose::cannot_read_records(e.to_string()))?;
    snapshot_db(&dir.policy_db(), &device_policy).map_err(compose::cannot_read_records)?;
    compose::policy_db(&staging.join(POLICY_DB), &device_policy, parts)?;
    compose::files_and_config(root, &staging, parts)?;
    let policy = PolicyStore::open(&staging.join(POLICY_DB)).map_err(corrupt)?;
    policy
        .try_record(&AuditEvent {
            ext: None,
            kind: AuditKind::Restore {
                grants_restored: match has(Part::Permissions) {
                    true => u32::try_from(summary.grants_restored.len()).unwrap_or(u32::MAX),
                    false => 0,
                },
                parts: parts.iter().map(|p| p.as_str().to_string()).collect(),
            },
        })
        .map_err(|e| ExportError::Io(format!("recording the restore: {e}")))?;
    // The secrets file as it will be, written before anything live moves.
    let staged_keys = staging.join("secrets.sealed");
    let adds_keys = !keys.is_empty();
    if adds_keys {
        let keys_err = |e: SecretError| ExportError::RestoreKeys(e.to_string());
        let open = open_cipher
            .ok_or_else(|| ExportError::RestoreKeys("this restore cannot add keys".into()))?;
        let store = SecretStore::open(
            dir.secrets_file(),
            open().map_err(keys_err)?,
            policy.clone(),
        );
        for name in store.write_merged(keys, &staged_keys).map_err(keys_err)? {
            policy
                .try_record(&AuditEvent {
                    ext: None,
                    kind: AuditKind::SecretChanged {
                        name,
                        removed: false,
                    },
                })
                .map_err(|e| ExportError::Io(format!("recording the restore: {e}")))?;
        }
    }
    drop(policy);
    // The overlay directory is swapped like the others, so the live one must exist, with its `js/version`: a bare
    // `js/overlay` would read as foreign JS data. This refuses JS data of another version (delete the data
    // directory), as every start does.
    crate::jsbuild::generations::GenerationStore::open(root)
        .map_err(|e| ExportError::Io(e.to_string()))?;
    // The store is swapped the same way, so the live one must exist; an empty one reads as absent at the next start.
    let live_store = crate::jsbuild::repo::store_dir(root);
    std::fs::create_dir_all(&live_store).map_err(io_err(&live_store))?;
    // And the packages a restore brought: a device that never had one has no folder of them.
    let incoming = root.join("packages/incoming");
    std::fs::create_dir_all(&incoming).map_err(io_err(&incoming))?;
    let swaps = compose::swaps(parts);
    for (rel, _) in &swaps {
        let d = staging.join(rel);
        std::fs::create_dir_all(&d).map_err(io_err(&d))?;
    }
    // The skills alone are swapped inside the live `vfs/files`.
    if swaps.iter().any(|(rel, _)| *rel == "vfs/files/skills") {
        let files = root.join("vfs/files");
        std::fs::create_dir_all(&files).map_err(io_err(&files))?;
        if files.join("skills").symlink_metadata().is_err() {
            std::fs::create_dir(files.join("skills")).map_err(io_err(&files))?;
        }
    }
    // An overlay-less backup leaves an empty directory: the restore replaces this device's generations with none.
    // The restored `harness.db` keeps the exporting install's stamp, marked as restored: the
    // next start backs up nothing (the archive is the copy) and refuses nothing older
    // (crate::backup).
    if has(Part::Conversations) {
        let staged_db = staging.join("db");
        if let Some(durable) = &summary.durable {
            crate::backup::write_stamp(
                &staged_db,
                &crate::backup::OpenedBy {
                    durable: durable.clone(),
                },
            )
            .map_err(io_err(&staged_db))?;
        }
        let marker = staged_db.join(crate::backup::RESTORED_MARKER);
        File::create(&marker).map_err(io_err(&marker))?;
    }
    // Everything staged reaches the disk before the swap points the data directory at it.
    sync_tree(&staging).map_err(io_err(&staging))?;
    // 4. Swap: each live directory to `.replaced`, then the staged one in.
    let replaced = root.join(REPLACED);
    let mut moves = 0;
    let swapped = (|| -> io::Result<bool> {
        std::fs::create_dir_all(replaced.join("vfs"))?;
        std::fs::create_dir_all(replaced.join("js"))?;
        for (rel, aside) in swaps {
            for (from, to) in [
                (root.join(rel), replaced.join(aside)),
                (staging.join(rel), root.join(rel)),
            ] {
                std::fs::rename(from, to)?;
                moves += 1;
                if stop_after == Some(moves) {
                    return Ok(false);
                }
            }
        }
        sync_dir(root)?;
        sync_dir(&root.join("vfs"))?;
        sync_dir(&root.join("vfs/files"))?;
        sync_dir(&root.join("js"))?;
        sync_dir(&root.join("packages"))?;
        Ok(true)
    })();
    match swapped {
        Ok(true) => {}
        Ok(false) => {
            cleanup.0 = None;
            return Err(ExportError::Io("restore stopped by test hook".into()));
        }
        Err(e) => {
            let rollback = roll_back_restore(root);
            return Err(ExportError::Io(format!(
                "moving the restored data in: {e} (rollback: {rollback:?})"
            )));
        }
    }
    // 5. Commit (one rename), then delete what was replaced.
    // The restored source folder has not been looked at: the record goes with what is replaced, in the same commit.
    if has(Part::Files) {
        let record = crate::jsbuild::follow::RECORD_PATH;
        match std::fs::rename(root.join(record), replaced.join(record)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                let rollback = roll_back_restore(root);
                return Err(ExportError::Io(format!(
                    "setting the source folder's record aside: {e} (rollback: {rollback:?})"
                )));
            }
            _ => {}
        }
    }
    let done = root.join(REPLACED_DONE);
    std::fs::rename(&replaced, &done).map_err(io_err(&replaced))?;
    moves += 1;
    if stop_after == Some(moves) {
        cleanup.0 = None;
        return Err(ExportError::Io("restore stopped by test hook".into()));
    }
    sync_dir(root).map_err(io_err(root))?;
    let _ = std::fs::remove_dir_all(&done);
    // The live proposals' rows were replaced by the archive's (none, see `stage`): their
    // staged files go too (P10). Whatever is left, `ExtensionStore::new` removes.
    if has(Part::Extensions) {
        let ext_staging = root.join(EXT_STAGING);
        let _ = std::fs::remove_dir_all(&ext_staging);
        let _ = std::fs::create_dir_all(&ext_staging);
    }
    // The pre-update copy was of the data just replaced: it goes too.
    if has(Part::Conversations) {
        let _ = std::fs::remove_dir_all(crate::backup::backups_dir(root));
    }
    // Last, so that a failure here leaves the restore otherwise complete.
    if adds_keys {
        std::fs::rename(&staged_keys, dir.secrets_file())
            .and_then(|()| sync_dir(&dir.keys_dir()))
            .map_err(|e| ExportError::KeysNotAdded(e.to_string()))?;
    }
    Ok(summary)
}

/// Decrypts and unpacks `archive` into `staging` (steps 2 and 3), checks it, and filters the
/// grants and approvals of the staged `policy.db`, which it returns open.
fn stage(
    archive: &Path,
    passphrase: &str,
    staging: &Path,
) -> Result<(RestoreSummary, Arc<PolicyStore>, Vec<secrets::Entry>), ExportError> {
    std::fs::create_dir_all(staging).map_err(io_err(staging))?;
    let mut hashed = HashingReader {
        file: File::open(archive).map_err(io_err(archive))?,
        hasher: Sha256::new(),
    };
    let decryptor = age::Decryptor::new(BufReader::new(&mut hashed)).map_err(age_err)?;
    let mut identity = age::scrypt::Identity::new(SecretString::from(passphrase.to_owned()));
    identity.set_max_work_factor(MAX_WORK_FACTOR);
    let reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(age_err)?;
    let mut tar = tar::Archive::new(reader);
    let mut databases = vec![];
    let mut files = 0;
    let mut user_files = 0;
    // Held in memory: credentials are never written to disk unsealed.
    let mut keys: Option<Zeroizing<Vec<u8>>> = None;
    let disk = DiskSpace::default();
    for entry in tar.entries().map_err(read_err)? {
        let mut entry = entry.map_err(read_err)?;
        let path = entry.path().map_err(read_err)?.into_owned();
        // `entry.path()` and `entry.size()` are what `unpack_in` writes: they honour GNU long
        // names and PAX `path` and `size` records, which the raw header fields do not.
        let Some((rel, is_dir)) = check_entry(&path, entry.header(), entry.size())? else {
            continue;
        };
        if rel == KEYS_MEMBER {
            if keys.is_some() || entry.size() > MAX_BACKUP_BYTES as u64 {
                return Err(ExportError::UnsafeArchive(format!("{path:?}: keys")));
            }
            let mut bytes = Zeroizing::new(Vec::with_capacity(entry.size() as usize));
            entry.read_to_end(&mut bytes).map_err(read_err)?;
            keys = Some(bytes);
            continue;
        }
        if let Some(file) = rel.strip_prefix("packages/") {
            // Into the folder the restore swaps in; the name is a hash and `.tgz`, so it cannot lead elsewhere.
            let incoming = staging.join("packages/incoming");
            std::fs::create_dir_all(&incoming).map_err(io_err(&incoming))?;
            let _room = room(&disk, &incoming, &rel, entry.size())?;
            entry.unpack(incoming.join(file)).map_err(read_err)?;
            continue;
        }
        if !is_dir && rel.starts_with("vfs/") {
            files += 1;
            user_files +=
                u64::from(rel.starts_with("vfs/files/") && !rel.starts_with("vfs/files/skills/"));
        } else if !is_dir && rel.ends_with(".db") {
            databases.push(rel);
        }
        if !entry.unpack_in(staging).map_err(read_err)? {
            return Err(ExportError::UnsafeArchive(format!("{path:?} escapes")));
        }
    }
    // Read to the end, so the stream's final chunk is authenticated too.
    io::copy(&mut tar.into_inner(), &mut io::sink()).map_err(read_err)?;
    // And the file to its end, so the digest covers every byte, trailing ones included.
    io::copy(&mut hashed, &mut io::sink()).map_err(io_err(archive))?;
    let digest: String = hashed
        .hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let manifest =
        std::fs::read(staging.join(MANIFEST)).map_err(|_| corrupt("no manifest.json"))?;
    let manifest: Value =
        serde_json::from_slice(&manifest).map_err(|e| corrupt(format!("manifest.json: {e}")))?;
    let format = manifest["format"]
        .as_u64()
        .ok_or_else(|| corrupt("manifest.json has no format"))?;
    if !(RELEASE_2_0_0..=FORMAT).contains(&format) {
        return Err(ExportError::UnsupportedFormat(
            u32::try_from(format).unwrap_or(u32::MAX),
        ));
    }
    if keys.is_some() && format < FORMAT {
        return Err(ExportError::UnsafeArchive(format!(
            "{KEYS_MEMBER} in format {format}"
        )));
    }
    let keys = match &keys {
        Some(bytes) => {
            secrets::parse_backup(bytes).map_err(|e| corrupt(format!("{KEYS_MEMBER}: {e}")))?
        }
        None => Vec::new(),
    };
    // The Durable version whose `harness.db` this is (optional, untrusted): a malformed one is
    // ignored (the restore then has no stamp, and the next start makes no backup of an archive);
    // a newer one than this build's is refused, since this build's Durable could break it.
    let durable = manifest["durable"]
        .as_str()
        .filter(|v| crate::backup::valid_version(v))
        .map(str::to_string);
    if let Some(v) = &durable {
        if crate::backup::is_newer(v, pidroid_runtime::bundle::DURABLE_VERSION) {
            return Err(ExportError::NewerDurable(v.clone()));
        }
    }
    if !databases.iter().any(|d| d == POLICY_DB) {
        return Err(corrupt("no policy/policy.db"));
    }
    for rel in &databases {
        let c = open_untrusted(&staging.join(rel)).map_err(|e| corrupt(format!("{rel}: {e}")))?;
        let check: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|e| corrupt(format!("{rel}: {e}")))?;
        if check != "ok" {
            return Err(corrupt(format!("{rel}: integrity check: {check}")));
        }
        if rel == POLICY_DB {
            crate::policy::check_schema(&c).map_err(corrupt)?;
        }
        if rel == SURFACES_DB {
            crate::surfaces::check_archived(&c).map_err(corrupt)?;
        }
    }

    // The skills' review record must be one this build reads (its version, every key and
    // hash), as `policy.db`'s schema must.
    match std::fs::read(staging.join(SKILLS_RECORD)) {
        Ok(bytes) => crate::skills::check_record(&bytes)
            .map_err(|e| corrupt(format!("{SKILLS_RECORD}: {e}")))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err(&staging.join(SKILLS_RECORD))(e)),
    }
    // So must the MCP servers. Read-only auto-allow is not restored (Task 4 fix round 1, M5):
    // its pins are digests of what a server showed the user on the device that exported, and
    // an archive is untrusted, so each restored server asks until the user allows it here.
    match std::fs::read(staging.join(MCP_CONFIG)) {
        Ok(bytes) => {
            crate::mcp::config::check_config(&bytes)
                .map_err(|e| corrupt(format!("{MCP_CONFIG}: {e}")))?;
            let mut store = crate::mcp::McpStore::open(&staging.join(CONFIG))
                .map_err(|e| corrupt(format!("{MCP_CONFIG}: {e}")))?;
            for s in store.servers() {
                if s.read_only_auto || s.pins.is_some() {
                    store
                        .set_read_only_auto(&s.name, None)
                        .map_err(|e| corrupt(format!("{MCP_CONFIG}: {e}")))?;
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err(&staging.join(MCP_CONFIG))(e)),
    }
    // And the overlay generations: untrusted input like the rest. Whether they fit this build's base is
    // reconciliation's job at the next start.
    crate::jsbuild::generations::GenerationStore::check_archived(staging)
        .map_err(|e| corrupt(format!("{OVERLAY_DIR}: {e}")))?;
    // And Rust's git store: it must open as a plain repository (no symlinked directories, no alternates).
    // Whether it holds the commits the generations replay from is reconciliation's job at the next start.
    check_store(staging)?;
    // And the custom providers.
    match std::fs::read(staging.join(PROVIDERS_CONFIG)) {
        Ok(bytes) => crate::providers::custom::check_config(&bytes)
            .map_err(|e| corrupt(format!("{PROVIDERS_CONFIG}: {e}")))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err(&staging.join(PROVIDERS_CONFIG))(e)),
    }

    // Only now is the staged policy.db trusted enough to open as a PolicyStore.
    let policy = PolicyStore::open(&staging.join(POLICY_DB)).map_err(corrupt)?;
    policy
        .with_tx(|tx| {
            // Grants for one chat are not restored. An "always" Allow on an extension's own
            // path goes with a Deny dropped here that it overlaps.
            compose::drop_allows_over(tx, "main", compose::LIVE_FOR_ONE_CHAT)?;
            tx.execute("DELETE FROM grants WHERE scope <> 'always'", [])?;
            // `/shared` grants name trees whose map (Kotlin prefs) and URI permissions are
            // install state, not in the archive: a restored grant would attach to whatever
            // tree has that name on this device. The user picks trees again.
            tx.execute(
                "DELETE FROM grants WHERE path = '/fs/shared' OR path LIKE '/fs/shared/%'",
                [],
            )?;
            tx.execute(
                "DELETE FROM approvals WHERE answer IS NULL
                   OR id IN (SELECT id FROM asks WHERE kind = 'approval')",
                [],
            )?;
            // What waited, or was answered and not carried out, belongs to calls and staged files this device
            // does not have.
            tx.execute("DELETE FROM asks", [])?;
            // Of the settings only the user's own come back; the others, and the usage
            // counts, are the exporting device's state.
            tx.execute(
                "DELETE FROM settings WHERE key NOT IN (?1, ?2)",
                compose::USER_SETTINGS,
            )?;
            tx.execute("DELETE FROM budget_usage", [])?;
            // Pending proposals are not restored (their files are in `ext-staging`, which is
            // not exported). Installed versions keep their pins, checked against the restored
            // files when each is loaded (`ExtensionStore::verify`).
            tx.execute("DELETE FROM reviews", [])?;
            tx.execute("DELETE FROM review_notes", [])?;
            // Nor is a skill proposal. A source change is a review, gone with them, so no approval waits to be
            // installed: only this device's user answers for what runs on it.
            tx.execute("DELETE FROM skill_proposals", [])?;
            tx.execute("DELETE FROM skill_proposal_files", [])?;
            // Backups hold no drafts: an archive that does is not made by PiDroid.
            tx.execute(crate::ui::drafts::DELETE_ALL, [])?;
            // Extension runs are bound to the archive's Durable tasks by route tokens this
            // device never issued: a restored run's rerun is refused at its gate and ends.
            tx.execute("DELETE FROM ext_runs", [])?;
            Ok(())
        })
        .map_err(corrupt)?;
    compose::settings(&policy)?;
    // The kept rows name installed directories: each must be a valid, self-consistent version
    // before anything builds a path from it.
    // A `tests_stamp` that is not text or a `bundled` that is not an integer (a crafted archive) is refused here rather
    // than failing later, when the store lists the versions.
    let bad_types: i64 = policy
        .with_tx(|tx| {
            Ok(tx.query_row(
                "SELECT count(*) FROM extensions WHERE typeof(tests_stamp) NOT IN ('text', 'null') \
                 OR typeof(bundled) != 'integer'",
                [],
                |r| r.get(0),
            )?)
        })
        .map_err(corrupt)?;
    if bad_types > 0 {
        return Err(corrupt(
            "an extension's tests_stamp or bundled is of the wrong type",
        ));
    }
    let rows: Vec<(String, String, String, String, bool)> = policy
        .with_tx(|tx| {
            let mut stmt = tx.prepare(
                "SELECT name, version, digest, manifest_json, active FROM extensions \
                 ORDER BY name, seq",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .map_err(corrupt)?;
    let mut extensions = Vec::with_capacity(rows.len());
    for (name, version, digest, manifest_json, active) in rows {
        crate::ext::store::check_row(&name, &version, &digest, &manifest_json)
            .map_err(|e| corrupt(format!("extension {name:?} {version:?}: {e}")))?;
        extensions.push(RestoredExtension {
            name,
            version,
            active,
        });
    }
    let broker = Broker::new(policy.clone(), Defaults::default(), Arc::new(SystemClock));
    let grants_restored = broker.admin().list().map_err(corrupt)?;
    for g in &grants_restored {
        // A lease is checked as the lasting grant of the same path would be.
        let scope = match g.scope {
            GrantScope::Once => GrantScope::Always,
            s => s,
        };
        validate_spec(&GrantSpec {
            verb: g.verb,
            path: g.path.clone(),
            matching: g.matching,
            mode: g.mode,
            scope,
            conversation: g.conversation.clone(),
            label: g.label.clone(),
        })
        .map_err(|e| corrupt(format!("grant {}: {e}", g.id)))?;
    }
    let mut names: Vec<String> = keys.iter().map(|e| e.name().to_owned()).collect();
    names.sort();
    let held = compose::held(staging, &policy)?;
    Ok((
        RestoreSummary {
            user_files,
            conversations: databases.iter().any(|d| d == HARNESS_DB),
            skills: held.skills,
            overlay: held.overlay,
            instructions: held.instructions,
            providers: held.providers,
            mcp_servers: held.mcp_servers,
            default_model: held.default_model,
            limits: held.limits,
            databases,
            files,
            grants_restored,
            digest,
            keys: names,
            extensions,
            durable,
        },
        policy,
        keys,
    ))
}

/// The archive file, hashing every byte read from it.
struct HashingReader {
    file: File,
    hasher: Sha256,
}

impl Read for HashingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

/// Checks one archive entry against the unpacking rules and returns its path (`/`-joined)
/// and whether it is a directory, or `None` for an entry that is skipped (not unpacked). `path` and `size` are the entry's own (`Entry::path`,
/// `Entry::size`), never the raw header's: tar 0.4.46 lets a PAX record override both
/// (`archive.rs` `next_entry_raw`, `entry.rs` `path`). The other fields checked here are read
/// from the header as unpacking reads them: the entry type, and the mode (a PAX record
/// changes only size, path, link path, uid and gid, and ownership is not restored).
fn check_entry(
    path: &Path,
    header: &tar::Header,
    size: u64,
) -> Result<Option<(String, bool)>, ExportError> {
    let unsafe_ = |why: &str| Err(ExportError::UnsafeArchive(format!("{path:?}: {why}")));
    // Only regular files and directories. There is no size cap: neither age nor tar
    // compresses, so the unpacked bytes never exceed the archive's. A cap must come back if
    // compression is ever added to the format.
    let is_dir = match header.entry_type() {
        tar::EntryType::Regular => false,
        tar::EntryType::Directory => true,
        t => return unsafe_(&format!("entry type {t:?}")),
    };
    // Unpacking applies the mode's permission bits; refuse modes that would lock us out.
    let need = if is_dir { 0o700 } else { 0o600 };
    if header.mode().map_err(read_err)? & need != need {
        return unsafe_("mode lacks owner access");
    }
    let mut parts = vec![];
    for c in path.components() {
        match c {
            Component::Normal(p) => match p.to_str() {
                Some(p) => parts.push(p),
                None => return unsafe_("non-UTF-8 path"),
            },
            _ => return unsafe_("not a plain relative path"),
        }
    }
    let rel = parts.join("/");
    let allowed = match parts.as_slice() {
        [MANIFEST] => !is_dir,
        ["keys", "secrets.json"] => !is_dir,
        ["policy"] => is_dir,
        ["policy", "policy.db"] => !is_dir,
        // A directory named like a database would slip past the database checks.
        ["db", ..] => is_dir != rel.ends_with(".db"),
        ["vfs", "files" | "extensions" | "inbox", ..] => true,
        ["packages", file] => !is_dir && is_package_file(file),
        [CONFIG] => is_dir,
        ["config", "instructions.md"] => !is_dir,
        ["config", "skills.json"] => !is_dir,
        ["config", "mcp.json"] => !is_dir,
        ["config", "providers.json"] => !is_dir,
        ["js"] | ["js", "overlay"] => is_dir,
        // Rust's git store: its objects and `shallow` (the store is checked after unpacking). Anything else in it is
        // skipped, never unpacked: the rest of the store is Rust's own (`HEAD`, `config`), written by the restore.
        ["js", "git"] => is_dir,
        ["js", "git", "objects", ..] => true,
        ["js", "git", "shallow"] => !is_dir,
        ["js", "git", ..] => return Ok(None),
        ["js", "overlay", "version" | "active"] => !is_dir,
        ["js", "overlay", id, rest @ ..]
            if id.parse::<u64>().is_ok_and(|n| n.to_string() == *id) =>
        {
            match rest {
                [] | ["files"] => is_dir,
                ["meta.json" | "index.json" | "parked"] => !is_dir,
                ["files", ..] => true,
                _ => false,
            }
        }
        _ => false,
    };
    if !allowed {
        return unsafe_("outside the archive's roots");
    }
    if rel == INSTRUCTIONS && size > MAX_INSTRUCTIONS_BYTES as u64 {
        return unsafe_("instructions over 32 KiB");
    }
    if rel == SKILLS_RECORD && size > MAX_RECORD_BYTES as u64 {
        return unsafe_("the skills record is over 1 MiB");
    }
    if rel == MCP_CONFIG && size > MAX_CONFIG_BYTES as u64 {
        return unsafe_("mcp.json is over 2 MiB");
    }
    if rel == PROVIDERS_CONFIG && size > MAX_PROVIDERS_BYTES as u64 {
        return unsafe_("providers.json is over 256 KiB");
    }
    // The generations' own files are bounded by the overlay caps; the rest are small records.
    if let ["js", "overlay", .., last] = parts.as_slice() {
        let cap = match *last {
            "version" | "active" => 32,
            "parked" => 64 * 1024,
            "meta.json" | "index.json" => 1024 * 1024,
            _ if parts.get(3) == Some(&"files") && !is_dir => {
                crate::jsbuild::overlay::MAX_FILE_BYTES as u64
            }
            _ => u64::MAX,
        };
        if !is_dir && size > cap {
            return unsafe_("an overlay file over its size cap");
        }
    }
    Ok(Some((rel, is_dir)))
}

/// Whether `name` is a package's compressed file as a backup names it: its SHA-512 in lowercase hex, `.tgz`.
fn is_package_file(name: &str) -> bool {
    name.strip_suffix(".tgz").is_some_and(|hex| {
        hex.len() == 128 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// fsyncs every file and directory under `dir`, `dir` included, children before their
/// directory.
pub(crate) fn sync_tree(dir: &Path) -> io::Result<()> {
    for e in WalkDir::new(dir).follow_links(false).contents_first(true) {
        let e = e?;
        if e.file_type().is_dir() {
            sync_dir(e.path())?;
        } else {
            File::open(e.path())?.sync_all()?;
        }
    }
    Ok(())
}

/// Opens an archive's database for checking: read-only, defensive, untrusted schema.
fn open_untrusted(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    c.execute_batch("PRAGMA trusted_schema=OFF")?;
    Ok(c)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::disk_space::RESERVE_BYTES;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn inspect_staging_is_private() {
        let dir = private_staging().unwrap();
        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(dir.path().starts_with(std::env::temp_dir()));
    }

    #[test]
    fn only_packages_named_by_their_hash_are_unpacked() {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o644);
        let hex = "0a".repeat(64);
        let good = format!("packages/{hex}.tgz");
        let found = check_entry(Path::new(&good), &header, 1).unwrap();
        assert_eq!(found, Some((good, false)));
        for bad in [
            format!("packages/../{hex}.tgz"),
            format!("packages/incoming/{hex}.tgz"),
            format!("packages/{hex}"),
            format!("packages/{}.tgz", "0a".repeat(63)),
            format!("packages/{}.tgz", "0A".repeat(64)),
            "packages/x.tgz".into(),
            "packages".into(),
        ] {
            assert!(check_entry(Path::new(&bad), &header, 1).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_package_that_would_eat_the_reserve_is_not_unpacked() {
        let disk = DiskSpace::new(|_| Ok(RESERVE_BYTES + 10));
        let at = Path::new("/");
        assert!(room(&disk, at, "packages/incoming/a.tgz", 10).is_ok());
        assert!(matches!(
            room(&disk, at, "packages/incoming/a.tgz", 11),
            Err(ExportError::NoSpace)
        ));
    }
}
