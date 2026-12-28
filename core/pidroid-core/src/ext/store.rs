//! The extension store (plan 2a Task 6): installed versions and their pins, and pending
//! proposals, in `policy.db`; a proposal's files in `<data>/ext-staging/<id>`; installed files
//! in `<data>/vfs/extensions/<name>/<version>`.
//!
//! Only trusted Rust installs: the runtime can stage a proposal (Task 8), and only the user's
//! answer installs it. An installed version is never changed (deleting it frees its number), and its pin (the snapshot's
//! digest) is checked by [`ExtensionStore::verify`] each time it is loaded, after a restore
//! too.
//!
//! Crash safety: files are written to a `.tmp` directory, synced and renamed into place before
//! the row that names them is committed; [`ExtensionStore::new`] removes every directory no row
//! names (a stale `.tmp`, or files whose row never committed). A crash leaves either nothing
//! or both.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use rusqlite::{params, OptionalExtension};
use tokio::sync::watch;

use super::manifest::{is_name, is_version, parse_manifest_any_name, Manifest};
use super::snapshot::{read_installed, ReadError, Snapshot, EXTENSION_RULES, PACKAGE_JSON};
use crate::broker::{Clock, SystemClock};
use crate::datadir::{sync_dir, DataDir};
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError, PolicyStore};

/// Most pending proposals (plan 2a "Extension rules").
pub const MAX_PENDING: usize = 8;
/// Most bytes of a proposal's card JSON: room for the card's source diff (at most 256 KiB,
/// `proposal::MAX_DIFF_BYTES`) and the rest of the card.
pub const MAX_CARD_BYTES: usize = 512 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ExtError {
    /// Refused; the text is for the user (or the agent).
    #[error("{0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    /// The installed files are not the pinned snapshot (changed, missing, breaking the snapshot
    /// rules, or a `package.json` that is not the row's manifest).
    #[error("{name} {version}: its files no longer match what you installed")]
    PinMismatch { name: String, version: String },
    #[error("extension files: {0}")]
    Io(String),
    #[error(transparent)]
    Policy(#[from] PolicyError),
}

impl From<rusqlite::Error> for ExtError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Policy(e.into())
    }
}

/// The API stamp is empty until a build has been loaded ([`crate::ext::api_stamp`]); a stamp made from nothing is
/// never recorded as a passed-tests stamp, or every later build would take it for current.
fn no_empty_stamp(stamp: &str) -> Result<(), ExtError> {
    if stamp.is_empty() {
        return Err(ExtError::Invalid(
            "PiDroid's JavaScript is not loaded yet, so the tests cannot be recorded as passed. Try again.".into(),
        ));
    }
    Ok(())
}

fn io(what: &Path) -> impl Fn(std::io::Error) -> ExtError + '_ {
    move |e| ExtError::Io(format!("{}: {e}", what.display()))
}

/// One installed version.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionVersion {
    pub name: String,
    pub version: String,
    /// The pin: the snapshot's [`digest`](Snapshot::digest), lowercase hex.
    pub digest: String,
    pub manifest: Manifest,
    pub installed_ms: u64,
    pub active: bool,
    pub load_error: Option<String>,
    /// The API stamp ([`api_stamp`](super::api_stamp)) its tests last passed under; `None`:
    /// they never passed.
    pub tests_stamp: Option<String>,
}

pub struct ExtensionStore {
    dir: Arc<DataDir>,
    policy: Arc<PolicyStore>,
    /// Serializes the changes that touch both files and rows.
    write: Mutex<()>,
    /// Bumped by every change of the versions or proposals ([`ExtensionStore::subscribe`]).
    changes: watch::Sender<u64>,
    /// Where an install records its reviewed skills ([`ExtensionStore::attach_skills`]).
    skills: OnceLock<Weak<crate::skills::Skills>>,
    #[cfg(feature = "test-hooks")]
    proposal_reads: std::sync::atomic::AtomicU32,
}

const COLUMNS: &str =
    "name, version, digest, manifest_json, installed_ms, active, load_error, tests_stamp";

impl ExtensionStore {
    /// The store of `dir`, whose `policy.db` is `policy`. Removes what no row names: staging
    /// directories without a proposal, and installed directories without a version (see the
    /// module docs).
    pub fn new(dir: Arc<DataDir>, policy: Arc<PolicyStore>) -> Result<Self, ExtError> {
        let store = Self {
            dir,
            policy,
            write: Mutex::new(()),
            changes: watch::Sender::new(0),
            skills: OnceLock::new(),
            #[cfg(feature = "test-hooks")]
            proposal_reads: Default::default(),
        };
        store.sweep()?;
        Ok(store)
    }

    /// The user's configuration directory (`mcp.json`).
    pub(crate) fn config_dir(&self) -> std::path::PathBuf {
        self.dir.config_dir()
    }

    /// The store of `dir` without [`ExtensionStore::new`]'s sweep, for when that sweep failed
    /// (nothing is removed, and the agent loads no extension from it) and for read-only queries
    /// while no agent runs (Settings reads the declared model providers this way).
    pub fn unswept(dir: Arc<DataDir>, policy: Arc<PolicyStore>) -> Self {
        Self {
            dir,
            policy,
            write: Mutex::new(()),
            changes: watch::Sender::new(0),
            skills: OnceLock::new(),
            #[cfg(feature = "test-hooks")]
            proposal_reads: Default::default(),
        }
    }

    /// A counter bumped whenever the installed versions (their active flag, load error, tests
    /// stamp) or the pending proposals change. The value means nothing; read the store on a change.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// The change counter's current value ([`ExtensionStore::subscribe`]).
    pub fn generation(&self) -> u64 {
        *self.changes.borrow()
    }

    /// Test-only: how many times [`ExtensionStore::proposals`] read the proposals.
    #[cfg(feature = "test-hooks")]
    pub fn debug_proposal_reads(&self) -> u32 {
        self.proposal_reads
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Tells the watchers something they derive from changed that the store itself did not (the built-ins' tool views,
    /// after PiDroid's own code was replaced).
    pub(crate) fn touch(&self) {
        self.changed();
    }

    fn changed(&self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// From now on, [`ExtensionStore::install`] records each new version's skills that its
    /// card showed in full in `skills`' review record (plan 2d Task 7;
    /// [`crate::skills::Skills::attach_extensions`] calls it). Once.
    pub fn attach_skills(&self, skills: Weak<crate::skills::Skills>) {
        let _ = self.skills.set(skills);
    }

    /// The pending proposals, oldest first: each id with its card JSON and when it was staged (Unix milliseconds).
    pub fn proposals(&self) -> Result<Vec<(String, String, i64)>, ExtError> {
        #[cfg(feature = "test-hooks")]
        self.proposal_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare(
                "SELECT id, card_json, created_ms FROM ext_proposals ORDER BY created_ms, id",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?)
    }

    /// Every installed version, by name, then install order.
    ///
    /// A name this build reserves (a built-in added since it was installed) is left out: nothing
    /// of it runs, routes or shows. [`ExtensionStore::all_versions`] has it, for managing it.
    pub fn versions(&self) -> Result<Vec<ExtensionVersion>, ExtError> {
        Ok(without_reserved(self.all_versions()?))
    }

    /// Every stored version, by name then install order, reserved names included.
    pub fn all_versions(&self) -> Result<Vec<ExtensionVersion>, ExtError> {
        self.query(&format!(
            "SELECT {COLUMNS} FROM extensions ORDER BY name, seq"
        ))
    }

    /// The active versions, in the order each name was first installed, reserved names left out
    /// as [`ExtensionStore::versions`] does.
    pub fn active(&self) -> Result<Vec<ExtensionVersion>, ExtError> {
        Ok(without_reserved(self.all_active()?))
    }

    /// [`ExtensionStore::active`] with reserved names, for the load that turns those off.
    pub(crate) fn all_active(&self) -> Result<Vec<ExtensionVersion>, ExtError> {
        self.query(&format!(
            "SELECT {COLUMNS} FROM extensions e WHERE active = 1 ORDER BY \
             (SELECT MIN(seq) FROM extensions f WHERE f.name = e.name)"
        ))
    }

    /// Stages `snap` as a proposal with the card `card_json` (opaque JSON, Task 8's
    /// `ProposalCard`; P9) and returns its id. `tests_stamp` is the API stamp its tests passed
    /// under; the installed version keeps it. It replaces the name's pending proposal. Refused
    /// when the manifest is invalid, the version is installed, or [`MAX_PENDING`] other names
    /// are pending.
    pub fn stage(
        &self,
        snap: &Snapshot,
        card_json: &str,
        tests_stamp: &str,
    ) -> Result<String, ExtError> {
        no_empty_stamp(tests_stamp)?;
        let m = snap.manifest().map_err(ExtError::Invalid)?;
        if card_json.len() > MAX_CARD_BYTES {
            return Err(ExtError::Invalid(format!(
                "the install card is {} bytes; at most {MAX_CARD_BYTES}",
                card_json.len()
            )));
        }
        serde_json::from_str::<serde_json::Value>(card_json)
            .map_err(|e| ExtError::Invalid(format!("card: {e}")))?;
        let _w = self.lock();
        self.check_stage(&m.name, &m.version)?;
        crate::providers::extension::check_provider_clash(self, &m.name, &m.providers)
            .map_err(ExtError::Invalid)?;
        super::secrets::check_secret_clash(self, &m.name, &m.secrets).map_err(ExtError::Invalid)?;
        let old: Option<String> = self.policy.with_tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT id FROM ext_proposals WHERE name = ?1",
                    [&m.name],
                    |r| r.get(0),
                )
                .optional()?)
        })?;
        let id = random_id()?;
        let staged = self.staging(&id);
        snap.write_to(&staged, &EXTENSION_RULES)
            .map_err(io(&staged))?;
        let digest = hex(&snap.digest());
        let stored = self.policy.with_tx(|tx| {
            tx.execute("DELETE FROM ext_proposals WHERE name = ?1", [&m.name])?;
            tx.execute(
                "INSERT INTO ext_proposals(id, name, version, digest, card_json, created_ms, \
                 tests_stamp) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    m.name,
                    m.version,
                    digest,
                    card_json,
                    now_ms(),
                    tests_stamp
                ],
            )?;
            Ok(())
        });
        if let Err(e) = stored {
            remove_dir(&staged);
            return Err(e.into());
        }
        if let Some(old) = old {
            remove_dir(&self.staging(&old));
        }
        self.changed();
        self.audit(
            &m.name,
            AuditKind::ExtensionProposed {
                name: m.name.clone(),
                version: m.version.clone(),
                digest,
            },
        );
        Ok(id)
    }

    /// Whether version `version` of `name` could be staged now: refused when it is installed or
    /// [`MAX_PENDING`] other names are pending. [`ExtensionStore::stage`] checks it again; a
    /// proposal checks it before its tests run, so a refusal does not wait for them.
    pub fn check_stage(&self, name: &str, version: &str) -> Result<(), ExtError> {
        let (installed, pending) = self.policy.with_tx(|tx| {
            let installed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM extensions WHERE name = ?1 AND version = ?2)",
                params![name, version],
                |r| r.get(0),
            )?;
            let pending: i64 = tx.query_row(
                "SELECT COUNT(*) FROM ext_proposals WHERE name <> ?1",
                [name],
                |r| r.get(0),
            )?;
            Ok((installed, pending))
        })?;
        if installed {
            return Err(ExtError::Invalid(format!(
                "version {version} of {name} is already installed; give the new one another version"
            )));
        }
        if usize::try_from(pending).unwrap_or(usize::MAX) >= MAX_PENDING {
            return Err(ExtError::Invalid(format!(
                "at most {MAX_PENDING} extensions may wait for an answer; ask the user to answer \
                 one first"
            )));
        }
        Ok(())
    }

    /// The card JSON proposal `id` was staged with.
    pub fn proposal_card(&self, id: &str) -> Result<String, ExtError> {
        self.policy
            .with_tx(|tx| {
                Ok(tx
                    .query_row(
                        "SELECT card_json FROM ext_proposals WHERE id = ?1",
                        [id],
                        |r| r.get(0),
                    )
                    .optional()?)
            })?
            .ok_or_else(|| ExtError::NotFound(format!("proposal {id}")))
    }

    /// Installs proposal `proposal`, inactive: its staged files, whose digest must still be
    /// the proposal's, are copied to `vfs/extensions/<name>/<version>`, then the version's row
    /// is added and the proposal removed in one transaction. Then, with skills attached
    /// ([`ExtensionStore::attach_skills`]), the skills its card showed in full are recorded
    /// as reviewed ([`crate::skills::Skills::record_extension_install`]); a failure to record
    /// is logged, and those skills stay to review in Settings.
    pub fn install(&self, proposal: &str) -> Result<ExtensionVersion, ExtError> {
        let _w = self.lock();
        let (name, version, digest, tests_stamp) = self.proposal(proposal)?;
        let card_json = self.proposal_card(proposal)?;
        let staged = self.staging(proposal);
        let snap = read_installed(&staged).map_err(|e| ExtError::Io(e.to_string()))?;
        if hex(&snap.digest()) != digest {
            return Err(ExtError::PinMismatch { name, version });
        }
        let m = snap.manifest().map_err(ExtError::Invalid)?;
        if (m.name.as_str(), m.version.as_str()) != (name.as_str(), version.as_str()) {
            return Err(ExtError::PinMismatch { name, version });
        }
        // Stage refuses an installed version, but the directory below is removed first, so check
        // again: an installed version's files are never touched.
        let installed: bool = self.policy.with_tx(|tx| {
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM extensions WHERE name = ?1 AND version = ?2)",
                params![name, version],
                |r| r.get(0),
            )?)
        })?;
        if installed {
            return Err(ExtError::Invalid(format!(
                "version {version} of {name} is already installed"
            )));
        }
        // Another extension may have been installed with the same provider since this one was staged.
        crate::providers::extension::check_provider_clash(self, &m.name, &m.providers)
            .map_err(ExtError::Invalid)?;
        super::secrets::check_secret_clash(self, &m.name, &m.secrets).map_err(ExtError::Invalid)?;
        let dest = self.installed_dir(&name, &version);
        let parent = dest.parent().expect("an installed dir has a parent");
        if !parent.exists() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
            let installed = self.dir.vfs_root().join("extensions");
            sync_dir(&installed).map_err(io(&installed))?;
        }
        // No row names this directory, so anything here is a crash's leftover.
        match std::fs::remove_dir_all(&dest) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(&dest)(e)),
            _ => {}
        }
        snap.write_to(&dest, &EXTENSION_RULES).map_err(io(&dest))?;
        let manifest_json = String::from_utf8_lossy(&snap.files[PACKAGE_JSON]).into_owned();
        let stored = self.policy.with_tx(|tx| {
            tx.execute(
                "INSERT INTO extensions(name, version, digest, manifest_json, installed_ms, seq, \
                 tests_stamp) VALUES (?1, ?2, ?3, ?4, ?5, \
                         (SELECT COALESCE(MAX(seq), 0) + 1 FROM extensions), ?6)",
                params![name, version, digest, manifest_json, now_ms(), tests_stamp],
            )?;
            tx.execute("DELETE FROM ext_proposals WHERE id = ?1", [proposal])?;
            Ok(())
        });
        if let Err(e) = stored {
            remove_dir(&dest);
            return Err(e.into());
        }
        remove_dir(&staged);
        self.record_skills(&snap, &m, &card_json);
        // Cached JS is content-addressed, but a new version is a cheap point to drop entries
        // no version uses any more (progress carry-over from Task 5).
        remove_dir(&self.dir.ext_js_cache_dir());
        self.changed();
        self.audit(
            &name,
            AuditKind::ExtensionInstalled {
                name: name.clone(),
                version: version.clone(),
                digest,
            },
        );
        self.version(&name, &version)
    }

    /// Records the installed `snap`'s skills shown in full on its card (`card_json`, the
    /// stored [`super::ProposalCard`]; one without skills records none).
    fn record_skills(&self, snap: &Snapshot, m: &Manifest, card_json: &str) {
        let Some(skills) = self.skills.get().and_then(Weak::upgrade) else {
            return;
        };
        let card: serde_json::Value = serde_json::from_str(card_json).unwrap_or_default();
        let listed: Vec<super::proposal::CardSkill> = card
            .get("skills")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        // The version the card compared with: the active one, or with the name off, another.
        let previous = ["previous", "diff_base"]
            .iter()
            .find_map(|k| card.get(*k).and_then(|v| v.as_str()));
        let hashes = match super::skills::extension_skills(snap, m) {
            Ok(found) => found.skills.into_iter().map(|s| (s.root, s.hash)).collect(),
            Err(e) => {
                log::warn!(target: "pidroid::ext", "skills of {} {}: {e}", m.name, m.version);
                return;
            }
        };
        if let Err(e) =
            skills.record_extension_install(&m.name, &m.version, previous, &listed, &hashes)
        {
            log::warn!(target: "pidroid::ext", "recording the skills of {} {}: {e}", m.name, m.version);
        }
    }

    /// Makes `version` the name's one active version, or, with `None`, disables the name. Either
    /// clears the load error of every version of it that says it was written for an older
    /// PiDroid, so that error marks a version turned off since the name's last such change.
    pub fn set_active(&self, name: &str, version: Option<&str>) -> Result<(), ExtError> {
        let _w = self.lock();
        let found = self.policy.with_tx(|tx| {
            // `version IS NULL` when disabling: the name must have some installed version.
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM extensions WHERE name = ?1 \
                 AND (?2 IS NULL OR version = ?2))",
                params![name, version],
                |r| r.get(0),
            )?;
            if !exists {
                return Ok(false);
            }
            tx.execute("UPDATE extensions SET active = 0 WHERE name = ?1", [name])?;
            tx.execute(
                "UPDATE extensions SET load_error = NULL WHERE name = ?1 AND load_error = ?2",
                params![name, crate::agent::old_style_reason(name)],
            )?;
            if let Some(v) = version {
                tx.execute(
                    "UPDATE extensions SET active = 1 WHERE name = ?1 AND version = ?2",
                    params![name, v],
                )?;
            }
            Ok(true)
        })?;
        if !found {
            return Err(ExtError::NotFound(match version {
                Some(v) => format!("version {v} of {name}"),
                None => format!("extension {name}"),
            }));
        }
        self.changed();
        let kind = match version {
            Some(v) => AuditKind::ExtensionEnabled {
                name: name.into(),
                version: v.into(),
            },
            None => AuditKind::ExtensionDisabled { name: name.into() },
        };
        self.audit(name, kind);
        Ok(())
    }

    /// Removes `version` of `name`, or with `None` every version: the rows first, then their
    /// files (a removal that fails or a crash leaves files no row names, which the next start
    /// sweeps). The caller turns an active version off first.
    pub fn delete(&self, name: &str, version: Option<&str>) -> Result<(), ExtError> {
        let _w = self.lock();
        let (removed, left) = self.policy.with_tx(|tx| {
            let removed = tx.execute(
                "DELETE FROM extensions WHERE name = ?1 AND (?2 IS NULL OR version = ?2)",
                params![name, version],
            )?;
            let left: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM extensions WHERE name = ?1)",
                [name],
                |r| r.get(0),
            )?;
            Ok((removed, left))
        })?;
        if removed == 0 {
            return Err(ExtError::NotFound(match version {
                Some(v) => format!("version {v} of {name}"),
                None => format!("extension {name}"),
            }));
        }
        // Only a name and version that had a row reach the file system.
        match version {
            Some(v) if left => remove_dir(&self.installed_dir(name, v)),
            _ => remove_dir(&self.dir.vfs_root().join("extensions").join(name)),
        }
        remove_dir(&self.dir.ext_js_cache_dir());
        self.changed();
        self.audit(
            name,
            AuditKind::ExtensionDeleted {
                name: name.into(),
                version: version.map(Into::into),
            },
        );
        Ok(())
    }

    /// Sets (or, with `None`, clears) the version's load error, shown in Settings.
    pub fn set_load_error(
        &self,
        name: &str,
        version: &str,
        err: Option<&str>,
    ) -> Result<(), ExtError> {
        let n = self.policy.with_tx(|tx| {
            Ok(tx.execute(
                "UPDATE extensions SET load_error = ?3 WHERE name = ?1 AND version = ?2",
                params![name, version, err],
            )?)
        })?;
        if n == 0 {
            return Err(ExtError::NotFound(format!("version {version} of {name}")));
        }
        self.changed();
        Ok(())
    }

    /// Records that the version's tests passed under API stamp `stamp`.
    pub fn set_tests_stamp(&self, name: &str, version: &str, stamp: &str) -> Result<(), ExtError> {
        no_empty_stamp(stamp)?;
        let n = self.policy.with_tx(|tx| {
            Ok(tx.execute(
                "UPDATE extensions SET tests_stamp = ?3 WHERE name = ?1 AND version = ?2",
                params![name, version, stamp],
            )?)
        })?;
        if n == 0 {
            return Err(ExtError::NotFound(format!("version {version} of {name}")));
        }
        self.changed();
        Ok(())
    }

    /// Reads `v`'s installed files; they must hash to its pin and their `package.json` must be
    /// the row's manifest (the one the loader uses), else [`ExtError::PinMismatch`] (also when
    /// they are missing or break the snapshot rules). [`ExtError::Io`] when they could not be
    /// read (out of file descriptors, an I/O error): not a mismatch, and they may read when
    /// tried again.
    pub fn verify(&self, v: &ExtensionVersion) -> Result<Snapshot, ExtError> {
        let mismatch = || ExtError::PinMismatch {
            name: v.name.clone(),
            version: v.version.clone(),
        };
        // `ExtensionVersion`'s fields are public: never build a path from unchecked parts.
        if !is_name(&v.name) || !is_version(&v.version) {
            return Err(mismatch());
        }
        let snap = read_installed(&self.installed_dir(&v.name, &v.version)).map_err(|e| {
            log::warn!(target: "pidroid::ext", "{} {}: {e}", v.name, v.version);
            match e {
                ReadError::Rules(_) => mismatch(),
                ReadError::Io(e) => ExtError::Io(format!("{} {}: {e}", v.name, v.version)),
            }
        })?;
        if hex(&snap.digest()) != v.digest {
            return Err(mismatch());
        }
        if snap.installed_manifest().ok().as_ref() != Some(&v.manifest) {
            log::warn!(target: "pidroid::ext", "{} {}: package.json is not the row's manifest", v.name, v.version);
            return Err(mismatch());
        }
        Ok(snap)
    }

    /// Drops proposal `proposal` and its staged files.
    pub fn reject(&self, proposal: &str) -> Result<(), ExtError> {
        let _w = self.lock();
        let (name, version, _, _) = self.proposal(proposal)?;
        self.policy.with_tx(|tx| {
            tx.execute("DELETE FROM ext_proposals WHERE id = ?1", [proposal])?;
            Ok(())
        })?;
        remove_dir(&self.staging(proposal));
        self.changed();
        self.audit(
            &name,
            AuditKind::ExtensionRejected {
                name: name.clone(),
                version,
            },
        );
        Ok(())
    }

    /// Proposal `id`'s name, version, digest and tests stamp.
    fn proposal(&self, id: &str) -> Result<(String, String, String, String), ExtError> {
        self.policy
            .with_tx(|tx| {
                Ok(tx
                    .query_row(
                        "SELECT name, version, digest, tests_stamp FROM ext_proposals \
                         WHERE id = ?1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?)
            })?
            .ok_or_else(|| ExtError::NotFound(format!("proposal {id}")))
    }

    fn version(&self, name: &str, version: &str) -> Result<ExtensionVersion, ExtError> {
        let sql = format!("SELECT {COLUMNS} FROM extensions WHERE name = ?1 AND version = ?2");
        self.policy
            .with_tx(|tx| {
                let mut stmt = tx.prepare(&sql)?;
                let row = stmt.query_row(params![name, version], read_row)?;
                to_version(row)
            })
            .map_err(Into::into)
    }

    fn query(&self, sql: &str) -> Result<Vec<ExtensionVersion>, ExtError> {
        Ok(self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare(sql)?;
            let rows = stmt.query_map([], read_row)?;
            rows.map(|r| to_version(r?)).collect()
        })?)
    }

    /// Removes the staging directories without a proposal, and every entry of
    /// `vfs/extensions` that is not an installed version's directory or its name's directory.
    fn sweep(&self) -> Result<(), ExtError> {
        let _w = self.lock();
        let (proposals, versions) = self.policy.with_tx(|tx| {
            let ids = tx
                .prepare("SELECT id FROM ext_proposals")?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<HashSet<_>>>()?;
            let versions = tx
                .prepare("SELECT name, version FROM extensions")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<HashSet<_>>>()?;
            Ok((ids, versions))
        })?;
        let staging = self.dir.ext_staging_dir();
        for (entry, name) in entries(&staging)? {
            if !proposals.contains(&name) {
                remove_entry(&entry);
            }
        }
        let names: HashSet<&str> = versions.iter().map(|(n, _)| n.as_str()).collect();
        let installed = self.dir.vfs_root().join("extensions");
        for (entry, name) in entries(&installed)? {
            if !names.contains(name.as_str()) || !entry.is_dir() || entry.is_symlink() {
                remove_entry(&entry);
                continue;
            }
            for (inner, version) in entries(&entry)? {
                if !versions.contains(&(name.clone(), version)) {
                    remove_entry(&inner);
                }
            }
        }
        Ok(())
    }

    fn staging(&self, id: &str) -> PathBuf {
        self.dir.ext_staging_dir().join(id)
    }

    fn installed_dir(&self, name: &str, version: &str) -> PathBuf {
        self.dir
            .vfs_root()
            .join("extensions")
            .join(name)
            .join(version)
    }

    fn audit(&self, name: &str, kind: AuditKind) {
        self.policy.record(AuditEvent {
            ext: Some(name.into()),
            kind,
        });
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.write.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `versions` less those whose name this build reserves ([`super::is_reserved_name`]).
fn without_reserved(mut versions: Vec<ExtensionVersion>) -> Vec<ExtensionVersion> {
    versions.retain(|v| !super::is_reserved_name(&v.name));
    versions
}

type Row = (
    String,
    String,
    String,
    String,
    i64,
    bool,
    Option<String>,
    Option<String>,
);

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
    ))
}

fn to_version(row: Row) -> Result<ExtensionVersion, PolicyError> {
    let (name, version, digest, manifest_json, installed_ms, active, load_error, tests_stamp) = row;
    // A reserved name is not corruption: a newer PiDroid's built-in may take an installed
    // extension's name. The agent leaves that extension off ([`super::is_reserved_name`]).
    let manifest = check_row(&name, &version, &digest, &manifest_json)
        .map_err(|e| PolicyError::Corrupt(format!("extension {name:?} {version:?}: {e}")))?;
    Ok(ExtensionVersion {
        name,
        version,
        digest,
        manifest,
        installed_ms: u64::try_from(installed_ms).unwrap_or(0),
        active,
        load_error,
        tests_stamp,
    })
}

/// Checks an `extensions` row, which may come from a restored archive: its manifest must parse
/// and name exactly the row's name and version (so both are valid path components), and the
/// digest must be 64 lowercase hex digits. Returns the manifest. It does not check the name against the build's
/// built-ins: a version whose name a built-in has stays stored, and the agent leaves it off.
pub(crate) fn check_row(
    name: &str,
    version: &str,
    digest: &str,
    manifest_json: &str,
) -> Result<Manifest, String> {
    let m = parse_manifest_any_name(manifest_json.as_bytes())?;
    if !is_name(name) || !is_version(version) || m.name != name || m.version != version {
        return Err(format!(
            "the row does not match its manifest ({:?} {:?})",
            m.name, m.version
        ));
    }
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("digest: not 64 lowercase hex digits".into());
    }
    Ok(m)
}

/// The entries of `dir` with their names (none if it does not exist); a name that is not
/// UTF-8 is given lossily, so it matches no row and is removed.
fn entries(dir: &Path) -> Result<Vec<(PathBuf, String)>, ExtError> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(io(dir)(e)),
    };
    rd.map(|e| {
        let e = e.map_err(io(dir))?;
        Ok((e.path(), e.file_name().to_string_lossy().into_owned()))
    })
    .collect()
}

fn remove_entry(path: &Path) {
    let r = match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        log::warn!(target: "pidroid::ext", "removing {}: {e}", path.display());
    }
}

fn remove_dir(path: &Path) {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            log::warn!(target: "pidroid::ext", "removing {}: {e}", path.display());
        }
        _ => {}
    }
}

fn random_id() -> Result<String, ExtError> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| ExtError::Io(format!("random: {e}")))?;
    Ok(hex(&b))
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn now_ms() -> i64 {
    i64::try_from(SystemClock.now_ms()).unwrap_or(i64::MAX)
}
