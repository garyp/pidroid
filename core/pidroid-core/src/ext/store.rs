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

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use rusqlite::params;
use tokio::sync::watch;

use super::bundle::ExtBuilds;
use super::manifest::{is_name, is_version, parse_manifest_any_name, Manifest};
use super::snapshot::{read_installed, ReadError, Snapshot, EXTENSION_RULES, PACKAGE_JSON};
use crate::broker::{Clock, SystemClock};
use crate::datadir::{sync_dir, DataDir};
use crate::jsbuild::packages::PackageStore;
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError, PolicyStore};
use crate::review::{self, diff, Origin, Review, Start, State};

/// The `kind` of an extension proposal's review.
pub(crate) const REVIEW_KIND: &str = "extension";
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

/// Refuses a card that is not JSON or is over [`MAX_CARD_BYTES`].
fn check_card(card_json: &str) -> Result<(), ExtError> {
    if card_json.len() > MAX_CARD_BYTES {
        return Err(ExtError::Invalid(format!(
            "the install card is {} bytes; at most {MAX_CARD_BYTES}",
            card_json.len()
        )));
    }
    serde_json::from_str::<serde_json::Value>(card_json)
        .map_err(|e| ExtError::Invalid(format!("card: {e}")))?;
    Ok(())
}

/// Whether review `id` is in `state`.
fn in_state(tx: &rusqlite::Transaction<'_>, id: &str, state: State) -> Result<bool, PolicyError> {
    Ok(review::get(tx, id)?.is_some_and(|r| r.state == state))
}

/// `text` as a note for the conversation `review` was proposed in, if it was proposed in one.
fn note_for(review: &Review, text: Option<(&str, &str)>) -> Result<Option<review::Note>, ExtError> {
    let Some((conversation, (text, line))) = review.origin.conversation.as_ref().zip(text) else {
        return Ok(None);
    };
    Ok(Some(review::Note {
        id: format!("review-{}", random_id()?),
        conversation: conversation.clone(),
        text: text.to_owned(),
        line: line.to_owned(),
    }))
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
    /// Installed with packages of its own: it runs from a build of its files and theirs, not from its files alone.
    pub bundled: bool,
}

pub struct ExtensionStore {
    dir: Arc<DataDir>,
    policy: Arc<PolicyStore>,
    /// Serializes the changes that touch both files and rows.
    write: Mutex<()>,
    /// Bumped by every change of the versions or proposals ([`ExtensionStore::subscribe`]).
    changes: watch::Sender<u64>,
    /// The reviews whose cards are being compared again in the background.
    rebuilding: Mutex<HashSet<String>>,
    /// Where an install records its reviewed skills ([`ExtensionStore::attach_skills`]).
    skills: OnceLock<Weak<crate::skills::Skills>>,
    /// The package store a card with packages is described from ([`ExtensionStore::attach_packages`]).
    packages: OnceLock<Arc<PackageStore>>,
    /// The memory that comparing files for a card's diff may take ([`diff::memory_budget`]).
    diff_memory: AtomicU64,
    #[cfg(feature = "test-hooks")]
    proposal_reads: std::sync::atomic::AtomicU32,
    #[cfg(feature = "test-hooks")]
    diff_hook: Mutex<Option<DiffHook>>,
}

/// The name of the spool the card `card_json` shows.
fn card_digest(card_json: &str) -> Option<String> {
    let card: serde_json::Value = serde_json::from_str(card_json).ok()?;
    Some(card.get("diff_digest")?.as_str()?.to_owned())
}

/// Test-only: what [`ExtensionStore::debug_on_diff_build`] runs.
#[cfg(feature = "test-hooks")]
pub type DiffHook = Arc<dyn Fn() + Send + Sync>;

const COLUMNS: &str =
    "name, version, digest, manifest_json, installed_ms, active, load_error, tests_stamp, bundled";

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
            rebuilding: Default::default(),
            skills: OnceLock::new(),
            packages: OnceLock::new(),
            diff_memory: AtomicU64::new(diff::memory_budget()),
            #[cfg(feature = "test-hooks")]
            proposal_reads: Default::default(),
            #[cfg(feature = "test-hooks")]
            diff_hook: Default::default(),
        };
        store.sweep()?;
        Ok(store)
    }

    /// Where the spools of the cards' diffs are.
    /// Gives the store the package store its cards are described from.
    pub fn attach_packages(&self, packages: Arc<PackageStore>) {
        let _ = self.packages.set(packages);
    }

    pub(crate) fn packages(&self) -> Option<&PackageStore> {
        self.packages.get().map(Arc::as_ref)
    }

    /// The builds of the versions that run with packages.
    pub fn builds(&self) -> ExtBuilds {
        ExtBuilds::new(self.dir.ext_builds_dir())
    }

    pub(crate) fn diff_dir(&self) -> PathBuf {
        self.dir.diff_cache_dir()
    }

    /// The memory that comparing files for a card's diff may take.
    pub(crate) fn diff_bounds(&self) -> diff::Bounds {
        diff::Bounds::new(
            self.diff_memory.load(Ordering::SeqCst),
            self.dir.diff_guard_dir(),
        )
    }

    /// Test-only: runs `hook` each time a card's diff is about to be compared again.
    #[cfg(feature = "test-hooks")]
    pub fn debug_on_diff_build(&self, hook: Option<DiffHook>) {
        *self.diff_hook.lock().unwrap_or_else(|e| e.into_inner()) = hook;
    }

    pub(crate) fn before_diff_build(&self) {
        #[cfg(feature = "test-hooks")]
        {
            // Cloned first: the hook runs without the lock.
            let hook = self
                .diff_hook
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(hook) = hook {
                hook();
            }
        }
    }

    /// Test-only: sets the memory of [`ExtensionStore::diff_bounds`].
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_diff_memory(&self, bytes: u64) {
        self.diff_memory.store(bytes, Ordering::SeqCst);
    }

    /// Test-only: leaves what a process that died comparing `new`, added as `path`, leaves.
    #[cfg(feature = "test-hooks")]
    pub fn debug_mark_diff(&self, path: &str, new: &[u8]) {
        let guard = self.dir.diff_guard_dir();
        let name = diff::marker_name(path, None, Some(new));
        std::fs::create_dir_all(&guard).expect("the folder");
        std::fs::write(guard.join(name), "").expect("a marker");
    }

    /// Test-only: the whole spooled diff named `digest` as text, empty when there is none.
    #[cfg(feature = "test-hooks")]
    pub fn debug_card_diff(&self, digest: &str) -> String {
        let Ok(spool) = diff::Spool::at(&self.diff_dir(), digest) else {
            return String::new();
        };
        let mut text = String::new();
        for n in 0..spool.summary().chunks {
            for row in spool.chunk(n).expect("a chunk") {
                if !row.continued && !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&row.text);
            }
        }
        text.push('\n');
        text
    }

    /// The diffs the reviews' cards show, by the name of their spools.
    fn card_digests(&self) -> BTreeSet<String> {
        let reviews = self.policy.with_tx(review::all).unwrap_or_else(|e| {
            log::warn!(target: "pidroid::ext", "reading the reviews: {e}");
            Vec::new()
        });
        reviews
            .iter()
            .filter_map(|r| card_digest(r.card_json.as_deref()?))
            .collect()
    }

    /// Removes the spools of the diffs in `before` that no review's card shows any longer.
    fn drop_spools(&self, before: BTreeSet<String>) {
        let dir = self.diff_dir();
        for digest in before.difference(&self.card_digests()) {
            diff::remove(&dir, digest);
        }
    }

    /// Removes the spool named `digest` unless a review's card shows it.
    pub(crate) fn drop_spool(&self, digest: &str) {
        let _w = self.lock();
        self.drop_spools(BTreeSet::from([digest.to_owned()]));
    }

    /// Marks review `id` as having its card compared again in the background; `false`: it already is.
    pub(crate) fn start_rebuild(&self, id: &str) -> bool {
        let mut rebuilding = self.rebuilding.lock().unwrap_or_else(|e| e.into_inner());
        rebuilding.insert(id.to_owned())
    }

    /// Ends what [`ExtensionStore::start_rebuild`] marked.
    pub(crate) fn end_rebuild(&self, id: &str) {
        let mut rebuilding = self.rebuilding.lock().unwrap_or_else(|e| e.into_inner());
        rebuilding.remove(id);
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
            rebuilding: Default::default(),
            skills: OnceLock::new(),
            packages: OnceLock::new(),
            diff_memory: AtomicU64::new(diff::memory_budget()),
            #[cfg(feature = "test-hooks")]
            proposal_reads: Default::default(),
            #[cfg(feature = "test-hooks")]
            diff_hook: Default::default(),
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

    /// The proposals shown to the user, oldest first: each id with its card JSON and when it was staged (Unix
    /// milliseconds).
    pub fn proposals(&self) -> Result<Vec<(String, String, i64)>, ExtError> {
        Ok(self
            .reviews()?
            .into_iter()
            .filter(|r| matches!(r.state, State::Waiting | State::Applying))
            .filter_map(|r| Some((r.id, r.card_json?, r.created_ms)))
            .collect())
    }

    /// Every review of an extension proposal, in any state, oldest first.
    pub(crate) fn reviews(&self) -> Result<Vec<Review>, ExtError> {
        #[cfg(feature = "test-hooks")]
        self.proposal_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut all = self.policy.with_tx(review::all)?;
        all.retain(|r| r.kind == REVIEW_KIND);
        Ok(all)
    }

    /// Extension proposal `id`'s review.
    pub(crate) fn review(&self, id: &str) -> Result<Review, ExtError> {
        self.policy
            .with_tx(|tx| review::get(tx, id))?
            .filter(|r| r.kind == REVIEW_KIND)
            .ok_or_else(|| ExtError::NotFound(format!("proposal {id}")))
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

    /// Stages `snap` as a proposal waiting for the user with the card `card_json` (opaque JSON, `ProposalCard`)
    /// and returns its id: [`ExtensionStore::begin`], then [`ExtensionStore::ready`]. `tests_stamp` is the API stamp
    /// its tests passed under; the installed version keeps it.
    pub fn stage(
        &self,
        snap: &Snapshot,
        card_json: &str,
        tests_stamp: &str,
    ) -> Result<String, ExtError> {
        self.stage_from(snap, card_json, tests_stamp, &Origin::default())
    }

    /// [`ExtensionStore::stage`], for a proposal made at `origin`.
    pub(crate) fn stage_from(
        &self,
        snap: &Snapshot,
        card_json: &str,
        tests_stamp: &str,
        origin: &Origin,
    ) -> Result<String, ExtError> {
        let staged = no_empty_stamp(tests_stamp)
            .and_then(|()| check_card(card_json))
            .and_then(|()| self.begin(snap, tests_stamp, origin))
            .and_then(|id| match self.ready(&id, card_json, tests_stamp) {
                Ok(()) => Ok(id),
                Err(e) => {
                    self.refuse(&id);
                    Err(e)
                }
            });
        // The card's diff was spooled for a review there is not.
        if let (Err(_), Some(digest)) = (&staged, card_digest(card_json)) {
            self.drop_spool(&digest);
        }
        staged
    }

    /// Keeps `snap` as a review being prepared and returns its id. The name's waiting proposal stays until this one is
    /// [`ExtensionStore::ready`]. Refused when the manifest is invalid, the version is installed, or
    /// [`MAX_PENDING`] other names are pending.
    pub(crate) fn begin(
        &self,
        snap: &Snapshot,
        tests_stamp: &str,
        origin: &Origin,
    ) -> Result<String, ExtError> {
        let m = snap.manifest().map_err(ExtError::Invalid)?;
        let _w = self.lock();
        self.check_stage(&m.name, &m.version)?;
        crate::providers::extension::check_provider_clash(self, &m.name, &m.providers)
            .map_err(ExtError::Invalid)?;
        super::secrets::check_secret_clash(self, &m.name, &m.secrets).map_err(ExtError::Invalid)?;
        let id = random_id()?;
        let staged = self.staging(&id);
        snap.write_to(&staged, &EXTENSION_RULES)
            .map_err(io(&staged))?;
        let digest = hex(&snap.digest());
        let stored = self.policy.with_tx(|tx| {
            review::begin(
                tx,
                &review::New {
                    id: &id,
                    kind: REVIEW_KIND,
                    item: &m.name,
                    version: &m.version,
                    digest: &digest,
                    stamp: tests_stamp,
                    origin,
                    created_ms: now_ms(),
                    base: "",
                    card_json: None,
                },
            )
        });
        if let Err(e) = stored {
            remove_dir(&staged);
            return Err(e.into());
        }
        Ok(id)
    }

    /// Puts the prepared proposal `id` up for the user with `card_json`, whose tests passed under `tests_stamp`. It
    /// replaces the name's waiting proposal.
    pub(crate) fn ready(
        &self,
        id: &str,
        card_json: &str,
        tests_stamp: &str,
    ) -> Result<(), ExtError> {
        self.put_up(id, card_json, tests_stamp, None)
    }

    /// [`ExtensionStore::ready`]; with `blocked`, why the proposal cannot be installed and what its conversation is
    /// told of that, in the same commit.
    pub(crate) fn put_up(
        &self,
        id: &str,
        card_json: &str,
        tests_stamp: &str,
        blocked: Option<(&str, &str)>,
    ) -> Result<(), ExtError> {
        check_card(card_json)?;
        let _w = self.lock();
        let mut shown = self.card_digests();
        shown.extend(card_digest(card_json));
        let review = self.review(id)?;
        let base = self.base_of(&review.item)?;
        let note = note_for(&review, blocked.map(|(_, note)| (note, "")))?;
        let replaced = self.policy.with_tx(|tx| {
            let replaced = review::ready(tx, id, card_json, &base, tests_stamp)?;
            // Only while it still waits: one answered during the check is told how that went.
            let waiting = in_state(tx, id, State::Waiting)?;
            if let Some((reason, _)) = blocked.filter(|_| waiting) {
                review::block(tx, id, reason)?;
                if let Some(note) = &note {
                    review::add_note(tx, note)?;
                }
            }
            Ok(replaced)
        })?;
        for old in replaced {
            remove_dir(&self.staging(&old));
        }
        self.changed();
        self.audit(
            &review.item,
            AuditKind::ExtensionProposed {
                name: review.item.clone(),
                version: review.version,
                digest: review.digest,
            },
        );
        self.drop_spools(shown);
        Ok(())
    }

    /// Drops a proposal that made no card, with its files.
    pub(crate) fn refuse(&self, id: &str) {
        let _w = self.lock();
        if let Err(e) = self.policy.with_tx(|tx| review::delete(tx, id)) {
            log::warn!(target: "pidroid::ext", "dropping proposal {id}: {e}");
        }
        remove_dir(&self.staging(id));
        self.changed();
    }

    /// The staged files of proposal `id`, checked against its digest.
    pub(crate) fn staged(&self, id: &str) -> Result<Snapshot, ExtError> {
        let review = self.review(id)?;
        let mismatch = || ExtError::PinMismatch {
            name: review.item.clone(),
            version: review.version.clone(),
        };
        // Files that are missing or break the rules will never read; anything else may next time.
        let snap = read_installed(&self.staging(id)).map_err(|e| match e {
            ReadError::Rules(_) => mismatch(),
            ReadError::Io(e) => ExtError::Io(e),
        })?;
        if hex(&snap.digest()) != review.digest {
            return Err(mismatch());
        }
        Ok(snap)
    }

    /// What a card of `name` is built against: the version it is compared with (the active one, or with none active the
    /// newest installed), as `<version>:<digest>|on` or `|off`; empty with none installed.
    pub(crate) fn base_of(&self, name: &str) -> Result<String, ExtError> {
        let versions = self.settled_versions()?;
        let mut mine = versions.iter().filter(|v| v.name == name);
        let active = mine.clone().find(|v| v.active);
        let on = if active.is_some() { "on" } else { "off" };
        Ok(active
            .or_else(|| mine.next_back())
            .map(|v| format!("{}:{}|{on}", v.version, v.digest))
            .unwrap_or_default())
    }

    /// Every version but those an unfinished apply has put in place: what a card compares with.
    pub(crate) fn settled_versions(&self) -> Result<Vec<ExtensionVersion>, ExtError> {
        let mut versions = self.all_versions()?;
        let applying = self.reviews()?;
        versions.retain(|v| {
            v.active
                || !applying.iter().any(|r| {
                    r.state == State::Applying && r.item == v.name && r.version == v.version
                })
        });
        Ok(versions)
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
            let pending = review::all(tx)?
                .into_iter()
                .filter(|r| r.kind == REVIEW_KIND && r.item != name)
                .map(|r| r.item)
                .collect::<HashSet<_>>()
                .len();
            Ok((installed, pending))
        })?;
        if installed {
            return Err(ExtError::Invalid(format!(
                "version {version} of {name} is already installed; give the new one another version"
            )));
        }
        if pending >= MAX_PENDING {
            return Err(ExtError::Invalid(format!(
                "at most {MAX_PENDING} extensions may wait for an answer; ask the user to answer \
                 one first"
            )));
        }
        Ok(())
    }

    /// The card JSON proposal `id` waits with.
    pub fn proposal_card(&self, id: &str) -> Result<String, ExtError> {
        self.review(id)?
            .card_json
            .ok_or_else(|| ExtError::NotFound(format!("proposal {id}")))
    }

    /// Installs proposal `proposal`, inactive, and ends its review: [`ExtensionStore::place`], then
    /// [`ExtensionStore::finish`].
    pub fn install(&self, proposal: &str) -> Result<ExtensionVersion, ExtError> {
        let version = self.place(proposal, false)?;
        self.finish(proposal, None)?;
        Ok(version)
    }

    /// Test-only: [`ExtensionStore::install`], as a version that runs from a build with its packages.
    #[cfg(feature = "test-hooks")]
    pub fn debug_install_bundled(&self, proposal: &str) -> Result<ExtensionVersion, ExtError> {
        let version = self.place(proposal, true)?;
        self.finish(proposal, None)?;
        Ok(version)
    }

    /// Installs the files of proposal `proposal`, inactive: its staged files, whose digest must still be the
    /// proposal's, are copied to `vfs/extensions/<name>/<version>`, then the version's row is added. The review stays,
    /// so a failure to load the version can put it back to waiting. `bundled` is recorded with the row.
    pub(crate) fn place(
        &self,
        proposal: &str,
        bundled: bool,
    ) -> Result<ExtensionVersion, ExtError> {
        let _w = self.lock();
        let review = self.review(proposal)?;
        let (name, version, digest) = (review.item, review.version, review.digest);
        let tests_stamp = review.stamp;
        no_empty_stamp(&tests_stamp)?;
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
                 tests_stamp, bundled) VALUES (?1, ?2, ?3, ?4, ?5, \
                         (SELECT COALESCE(MAX(seq), 0) + 1 FROM extensions), ?6, ?7)",
                params![
                    name,
                    version,
                    digest,
                    manifest_json,
                    now_ms(),
                    tests_stamp,
                    bundled
                ],
            )?;
            Ok(())
        });
        if let Err(e) = stored {
            remove_dir(&dest);
            return Err(e.into());
        }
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

    /// Ends the review of proposal `proposal`, whose version is installed, leaving `note` for the conversation that
    /// proposed it in the same commit: the skills its card showed in full are recorded as reviewed, and its staged
    /// files removed. A review ends once, so its conversation is told once.
    pub(crate) fn finish(
        &self,
        proposal: &str,
        note: Option<(&str, &str)>,
    ) -> Result<(), ExtError> {
        let _w = self.lock();
        let shown = self.card_digests();
        let review = self.review(proposal)?;
        let snap = self.staged(proposal);
        let note = note_for(&review, note)?;
        self.policy.with_tx(|tx| {
            if let Some(note) = &note {
                review::add_note(tx, note)?;
            }
            review::delete(tx, proposal)
        })?;
        // The version is in place whatever happens to its skills' records.
        match snap.and_then(|s| Ok((s.manifest().map_err(ExtError::Invalid)?, s))) {
            Ok((m, snap)) => {
                self.record_skills(&snap, &m, review.card_json.as_deref().unwrap_or("{}"))
            }
            Err(e) => {
                log::warn!(target: "pidroid::ext", "recording the skills of {}: {e}", review.item)
            }
        }
        remove_dir(&self.staging(proposal));
        self.changed();
        self.drop_spools(shown);
        Ok(())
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
        self.builds().remove(name, version.filter(|_| left));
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
        self.dismiss(proposal, None)
    }

    /// [`ExtensionStore::reject`], leaving `note` for the conversation that proposed it.
    pub(crate) fn dismiss(
        &self,
        proposal: &str,
        note: Option<(&str, &str)>,
    ) -> Result<(), ExtError> {
        let _w = self.lock();
        let shown = self.card_digests();
        let review = self.review(proposal)?;
        let note = note_for(&review, note)?;
        let dismissed = self.policy.with_tx(|tx| {
            if !in_state(tx, proposal, State::Waiting)? {
                return Ok(false);
            }
            if let Some(note) = &note {
                review::add_note(tx, note)?;
            }
            review::delete(tx, proposal)?;
            Ok(true)
        })?;
        if !dismissed {
            return Err(ExtError::Invalid(
                "That proposal was already answered or replaced.".into(),
            ));
        }
        remove_dir(&self.staging(proposal));
        self.changed();
        self.audit(
            &review.item,
            AuditKind::ExtensionRejected {
                name: review.item.clone(),
                version: review.version,
            },
        );
        self.drop_spools(shown);
        Ok(())
    }

    /// Ends the review of waiting proposal `proposal` for a reason that is not the user's answer, removes its files and
    /// leaves `note` for its conversation. `false`: it is not waiting, and nothing was done.
    pub(crate) fn withdraw(&self, proposal: &str, note: Option<&str>) -> Result<bool, ExtError> {
        self.withdraw_from(State::Waiting, proposal, note)
    }

    /// [`ExtensionStore::withdraw`] of a review in state `state`.
    pub(crate) fn withdraw_from(
        &self,
        state: State,
        proposal: &str,
        note: Option<&str>,
    ) -> Result<bool, ExtError> {
        let _w = self.lock();
        let shown = self.card_digests();
        let note = note_for(&self.review(proposal)?, note.map(|t| (t, "")))?;
        let withdrawn = self.policy.with_tx(|tx| {
            if !in_state(tx, proposal, state)? {
                return Ok(false);
            }
            if let Some(note) = &note {
                review::add_note(tx, note)?;
            }
            review::delete(tx, proposal)?;
            Ok(true)
        })?;
        if withdrawn {
            remove_dir(&self.staging(proposal));
            self.changed();
        }
        self.drop_spools(shown);
        Ok(withdrawn)
    }

    /// Replaces the card of waiting proposal `proposal`, built against `base`.
    pub(crate) fn recard(
        &self,
        proposal: &str,
        card_json: &str,
        base: &str,
    ) -> Result<(), ExtError> {
        check_card(card_json)?;
        let _w = self.lock();
        let mut shown = self.card_digests();
        shown.extend(card_digest(card_json));
        self.policy
            .with_tx(|tx| review::recard(tx, proposal, card_json, base))?;
        self.changed();
        self.drop_spools(shown);
        Ok(())
    }

    /// [`review::start_apply`]: only one answer of a waiting proposal gets through, and only to the card with
    /// `card_digest`.
    pub(crate) fn start_apply(&self, proposal: &str, card_digest: &str) -> Result<Start, ExtError> {
        let started = self
            .policy
            .with_tx(|tx| review::start_apply(tx, proposal, card_digest))?;
        if started == Start::Started {
            self.changed();
        }
        Ok(started)
    }

    /// [`review::fail`], with `note` for the conversation that proposed it.
    pub(crate) fn fail(
        &self,
        proposal: &str,
        reason: &str,
        retry: bool,
        blocked: bool,
        note: Option<&str>,
    ) -> Result<(), ExtError> {
        let _w = self.lock();
        let shown = self.card_digests();
        let note = note_for(&self.review(proposal)?, note.map(|t| (t, "")))?;
        let kept = self.policy.with_tx(|tx| {
            if !in_state(tx, proposal, State::Applying)? {
                return Ok(true);
            }
            if let Some(note) = &note {
                review::add_note(tx, note)?;
            }
            review::fail(tx, proposal, reason, retry, blocked)
        })?;
        if !kept {
            remove_dir(&self.staging(proposal));
        }
        self.changed();
        self.drop_spools(shown);
        Ok(())
    }

    /// What conversations have still to be told.
    pub(crate) fn notes(&self) -> Result<Vec<review::Note>, ExtError> {
        Ok(self.policy.with_tx(review::notes)?)
    }

    /// The note was delivered, or its conversation is gone.
    pub(crate) fn drop_note(&self, id: &str) -> Result<(), ExtError> {
        self.policy.with_tx(|tx| review::drop_note(tx, id))?;
        Ok(())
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
        // Every spool is made again when asked for.
        diff::clear(&self.diff_dir());
        let (proposals, versions, bundled) = self.policy.with_tx(|tx| {
            let ids = review::all(tx)?
                .into_iter()
                .filter(|r| r.kind == REVIEW_KIND)
                .map(|r| r.id)
                .collect::<HashSet<_>>();
            let versions = tx
                .prepare("SELECT name, version FROM extensions")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<HashSet<_>>>()?;
            let bundled = tx
                .prepare("SELECT name, version FROM extensions WHERE bundled = 1")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<BTreeSet<_>>>()?;
            Ok((ids, versions, bundled))
        })?;
        self.builds().sweep(&bundled);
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
    bool,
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
        r.get(8)?,
    ))
}

fn to_version(row: Row) -> Result<ExtensionVersion, PolicyError> {
    let (
        name,
        version,
        digest,
        manifest_json,
        installed_ms,
        active,
        load_error,
        tests_stamp,
        bundled,
    ) = row;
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
        bundled,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_version_records_whether_it_is_bundled() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Arc::new(DataDir::open(tmp.path().join("data")).unwrap());
        let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
        let store = ExtensionStore::new(dir, policy).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter");
        let snap = crate::ext::read_draft(&fixture).unwrap();
        let id = store.stage(&snap, "{}", "s").unwrap();
        assert!(store.place(&id, true).unwrap().bundled);
        let mut next = snap.clone();
        let mut pkg: serde_json::Value = serde_json::from_slice(&next.files[PACKAGE_JSON]).unwrap();
        pkg["version"] = "9.0.0".into();
        next.files
            .insert(PACKAGE_JSON.into(), serde_json::to_vec(&pkg).unwrap());
        let id = store.stage(&next, "{}", "s").unwrap();
        assert!(!store.install(&id).unwrap().bundled);
    }
}
