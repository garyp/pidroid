//! Installing an approved source change, and rolling back.
//!
//! An install consumes the user's approval ([`SourceProposals::take_approved`]) on every attempt, whether it then
//! succeeds or fails: while the approval stays, no new proposal can be staged. It installs exactly what the card showed:
//! the pinned [`super::ProposedCommit`] and the bytecode of the candidate that passed ([`CandidateReport::bundle`]), never the
//! working copy as it is later. In order:
//!
//! 1. the approval is checked against itself (the report is of this snapshot) and against the disk (the same generation is
//!    still active on the same base build, [`StagedSource::is_current`]);
//! 2. the passed candidate's bytecode and derived facts are written to the bytecode cache under the key of the tree they
//!    were built from, so the restart finds them there and builds nothing;
//! 3. the overlay becomes a new generation and the active one ([`GenerationStore::install`]); from here a crash boots it;
//! 4. when no turn is running ([`InstallHost::when_idle`]) the runtime restarts onto it ([`InstallHost::restart_onto_active`]),
//!    and the derived registry, import map, tool views and skills follow the new build there.
//!
//! A restart that fails puts the disk back to what ran before, parks the failed generation with the reason, and restarts
//! onto the old build. Rollback ([`set_generation`]) is the same switch, to any kept generation or to the base alone, and
//! also waits for idle. Both run under [`InstallEnv::lock`], so two switches never interleave.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;

use super::cache::{BytecodeCache, CacheKey, CachedBuild};
use super::card::{cut_chars, marked_cut};
use super::generations::{Change, GenMeta, GenSummary, GenerationStore, SmokeResults};
use super::git::{self, GitError};
use super::proposal::{Approved, SourceProposals};
use super::reconcile::{Evaluate, MAX_COMMITS};
use super::repo;
use super::source::{BaseManifest, BaseTree};
use crate::broker::Clock;
use crate::disk_space::DiskSpace;
use crate::ext::proposal::MAX_DESCRIPTION_CHARS;

/// What an install needs of the running agent.
#[async_trait]
pub trait InstallHost: Send + Sync {
    /// Returns once no turn is running (`true`), or as soon as the agent is closing (`false`: the switch ends there
    /// and the disk keeps what it was set to, which the next start boots).
    async fn when_idle(&self) -> bool;
    /// The agent is closed or closing: no switch may touch the disk or start a runtime any more.
    fn closed(&self) -> bool;
    /// Returns once the agent is closing, for work that a close must not wait for.
    async fn closing(&self);
    /// Loads the build of the generation that is active on disk (from the bytecode cache, else building it), makes its
    /// derived facts and skills the running ones, and restarts the runtime onto it. `Err` is the reason, in plain words.
    async fn restart_onto_active(&self) -> Result<(), RestartFailure>;
    /// What checks a version made for an earlier PiDroid, and the disk it asks whether there is room.
    fn checker(&self) -> (Arc<dyn Evaluate>, DiskSpace);
}

/// Why a restart onto the active generation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartFailure {
    /// In plain words.
    pub reason: String,
    /// The failure came from the phone or a build that may work on another try (a converter timeout, a full disk), not
    /// from the code: the generation is then not set aside.
    pub retryable: bool,
}

/// Everything [`install_snapshot`] and [`set_generation`] work with.
pub struct InstallEnv {
    /// The data directory's root.
    pub root: PathBuf,
    pub proposals: Arc<SourceProposals>,
    pub host: Arc<dyn InstallHost>,
    pub clock: Arc<dyn Clock>,
    /// Held across a whole switch, so an install and a rollback never interleave.
    pub lock: Arc<tokio::sync::Mutex<()>>,
}

/// Why an install or a rollback did not happen. The text is the user's, as the Inbox or Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    #[error("There is no approved change waiting to be installed.")]
    NothingApproved,
    /// The approval is of another card than the one asked for, or the report is not of its snapshot, or the snapshot
    /// changed after it was pinned.
    #[error("This change is not what was shown on the card, so it was not installed. Ask the assistant to propose it again.")]
    NotWhatWasShown,
    #[error("PiDroid's source changed after this change was prepared, so it was not installed. Ask the assistant to propose it again.")]
    Stale,
    #[error("PiDroid could not save the change ({0}), so it was not installed.")]
    Disk(String),
    /// The change could not be written because the phone has no room for it.
    #[error("Your phone's storage is full, so PiDroid could not change its code. Free up some space, then try again.")]
    StorageFull,
    /// As [`InstallError::StorageFull`], for an approved change: the approval is used up, so there is nothing to try
    /// again.
    #[error("Your phone's storage is full, so the change was not installed. Free up some space, then ask the assistant to propose it again.")]
    ApprovedNotSaved,
    #[error("That version of PiDroid's code is no longer on this phone.")]
    Gone,
    /// The agent was closed while the switch waited for idle.
    #[error("PiDroid was stopped before the change took effect. It is saved, and takes effect the next time PiDroid starts.")]
    Stopped,
    #[error("That version was set aside. Try it again in Settings, under PiDroid's own code.")]
    Parked,
    #[error("An update replaced that version, so there is nothing to try again.")]
    Replaced,
    /// A version made for an earlier PiDroid did not pass its check on this one; the reason.
    #[error("That version does not work with this PiDroid, so nothing changed: {0}")]
    CheckFailed(String),
    #[error("PiDroid could not check that version just now, so nothing changed. Try again later.")]
    CheckDeferred,
    /// The runtime would not start on the new build; the old one runs again.
    #[error("PiDroid could not start with the new code just now ({0}), so it went back to the code it was running before. The change is kept: try turning it on again in Settings, under PiDroid's own code.")]
    StartFailedRetryable(String),
    /// As [`InstallError::StartFailed`].
    #[error("PiDroid could not start with the new code ({0}), so it went back to the code it was running before.")]
    StartFailed(String),
    /// As [`InstallError::StartFailed`], for a version the user tried again.
    #[error("PiDroid could not start with this version ({0}), so it went back to the code it was running before.")]
    RetryFailed(String),
    /// As [`InstallError::StartFailedRetryable`], for a version the user tried again.
    #[error("PiDroid could not start with this version just now ({0}), so it went back to the code it was running before. Try again later.")]
    RetryFailedForNow(String),
    /// The runtime would not start on the new build, and not on the old one either.
    #[error(
        "PiDroid could not start with the new code ({0}), and could not go back either ({1})."
    )]
    StuckAfterFailedStart(String, String),
}

impl InstallError {
    /// Whether the code running before the install still runs and the text above does not already say so.
    pub(crate) fn leaves_code_unsaid(&self) -> bool {
        matches!(
            self,
            Self::NotWhatWasShown | Self::Stale | Self::Disk(_) | Self::ApprovedNotSaved
        )
    }
}

pub(super) fn disk(e: impl std::fmt::Display) -> InstallError {
    InstallError::Disk(e.to_string())
}

/// A failed write of the generations.
pub(super) fn write_failed(e: std::io::Error) -> InstallError {
    match e.kind() {
        std::io::ErrorKind::StorageFull => InstallError::StorageFull,
        _ => disk(e),
    }
}

/// Makes `back` active again after a switch that did not start. A full disk has no room for the new pointer file, so the
/// one in place is removed to make it: if the process dies in between, or the second write fails too, the next start
/// boots the original code, with every version kept.
fn activate_back(store: &GenerationStore, back: Option<u64>) -> std::io::Result<()> {
    match store.activate(back) {
        Err(e) if e.kind() == std::io::ErrorKind::StorageFull => {
            store.activate(None)?;
            store.activate(back)
        }
        done => done,
    }
}

/// `bytes` as lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The installed base: its manifest and its tree's files.
pub(super) fn read_base(root: &Path) -> Result<(BaseTree, pidroid_bundle::Tree), InstallError> {
    let dir = root.join("js").join("base");
    let manifest: BaseManifest =
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).map_err(disk)?)
            .map_err(disk)?;
    let base = BaseTree { dir, manifest };
    let tree = base.load_tree_verified().map_err(disk)?;
    Ok((base, tree))
}

/// The record of the changes in the commits `base_commit..commit` of Rust's source store ([`merged_changes`]).
fn installed_changes(
    root: &Path,
    base_commit: &str,
    commit: &str,
    records: &[&GenMeta],
    active: Option<&GenMeta>,
) -> Result<Vec<Change>, GitError> {
    let id = |hex: &str| gix::ObjectId::from_hex(hex.as_bytes()).map_err(|_| GitError::NotFound);
    let store = git::open_isolated(&repo::store_dir(root))?;
    let chain = git::first_parent_chain(&store, id(base_commit)?, id(commit)?, MAX_COMMITS)?;
    let chain: Vec<String> = chain.iter().map(ToString::to_string).collect();
    Ok(merged_changes(&chain, records, active))
}

/// The record of a version that holds the commits `chain` (oldest first), with what the user approved for each. `records`
/// are those of every kept version, newest first, and `active` that of the one that runs: each commit is its own
/// approval, unless a version records an earlier one for it. The changes an update dropped, which have no commit, keep
/// their place among the others, as the newest version that holds a commit of `chain` (else `active`) records them.
fn merged_changes(chain: &[String], records: &[&GenMeta], active: Option<&GenMeta>) -> Vec<Change> {
    let holds = |m: &&&GenMeta| {
        m.changes
            .iter()
            .any(|r| r.commit.as_ref().is_some_and(|c| chain.contains(c)))
    };
    let previous = records.iter().find(holds).copied().or(active);
    let in_chain = |r: &Change| r.commit.as_ref().is_some_and(|c| chain.contains(c));
    let mut changes = Vec::new();
    let mut recorded = previous.map_or(&[][..], |p| &p.changes).iter().peekable();
    for c in chain {
        let is_this = |r: &Change| r.commit.as_ref() == Some(c);
        if recorded.clone().any(is_this) {
            // The dropped changes recorded before this commit; a commit between them is no longer held.
            while let Some(r) = recorded.next().filter(|r| !is_this(r)) {
                if r.commit.is_none() {
                    changes.push(r.clone());
                }
            }
        } else {
            // A new or amended commit: the dropped changes that come next stay ahead of it, and it takes the place of
            // the commit recorded there if the chain holds that one no more.
            while let Some(r) = recorded.next_if(|r| r.commit.is_none()) {
                changes.push(r.clone());
            }
            recorded.next_if(|r| !in_chain(r));
        }
        let approved = records
            .iter()
            .find_map(|m| m.changes.iter().find(|r| is_this(r)))
            .map_or_else(|| c.clone(), |r| r.approved.clone());
        changes.push(Change {
            approved,
            commit: Some(c.clone()),
        });
    }
    changes.extend(recorded.filter(|r| r.commit.is_none()).cloned());
    changes
}

/// Steps 1 to 3, on a blocking thread: checks the approval, caches the candidate's build, writes the generation. Returns
/// its id and the one active before it.
fn write_generation(
    root: &Path,
    approved: Approved,
    now_ms: u64,
) -> Result<(u64, Option<u64>), InstallError> {
    let Approved { staged, report, .. } = approved;
    let Some(report) = report else {
        return Err(InstallError::NotWhatWasShown);
    };
    // The report is of this snapshot, the snapshot is the one that was pinned, and the candidate passed.
    let pinned = staged.proposed.digest;
    if report.digest != pinned
        || report.based_on != staged.based_on
        || report.base_commit != staged.base_commit
        || staged.proposed.overlay.digest() != pinned
    {
        return Err(InstallError::NotWhatWasShown);
    }
    let (Some(bundle), Some(derived)) = (report.bundle(), report.derived.as_ref()) else {
        return Err(InstallError::NotWhatWasShown);
    };
    let (base, base_tree) = read_base(root)?;
    let store = GenerationStore::open(root).map_err(disk)?;
    if !staged.is_current(&store, &base.manifest.repo_commit) {
        return Err(InstallError::Stale);
    }
    let active = store.read_active().map_err(disk)?;
    let previous = active.as_ref().map(|(id, _, _)| *id);
    let key_of = |tree: &pidroid_bundle::Tree| CacheKey {
        tree_hash: pidroid_bundle::tree_hash(tree),
        rolldown: pidroid_bundle::ROLLDOWN_VERSION.to_string(),
        quickjs: base.manifest.quickjs.clone(),
        interface: crate::agent::INTERFACE_VERSION,
    };
    let tree = staged
        .proposed
        .overlay
        .apply(&base_tree)
        .map_err(|e| InstallError::Disk(format!("the edits do not apply: {e}")))?;
    // The candidate's bytecode is what the smoke suite ran: cache it under the key of the tree it was built from, so the
    // restart loads it. The builds a rollback goes back to (the original code, and the one that ran until now) stay too.
    // A cache that cannot be written costs a rebuild at the restart, not the install.
    let key = key_of(&tree);
    let mut keep = vec![key.clone(), key_of(&base_tree)];
    if let Some((_, overlay, _)) = &active {
        if let Ok(running) = overlay.apply(&base_tree) {
            keep.push(key_of(&running));
        }
    }
    let put = BytecodeCache::open(&root.join("js").join("cache")).and_then(|cache| {
        cache.put(
            &key,
            &CachedBuild {
                entry: bundle.entry.clone(),
                chunks: bundle.chunks.clone(),
                derived: derived.clone(),
            },
        )?;
        cache.evict(&keep);
        Ok(())
    });
    if let Err(e) = put {
        log::warn!(target: "pidroid::jsbuild", "caching the installed build: {e}");
    }
    // The record says what was approved; a store that cannot be read for it does not undo the approval.
    let kept = store.list();
    let records: Vec<&GenMeta> = kept.iter().rev().map(|g| &g.meta).collect();
    let changes = installed_changes(
        root,
        &staged.base_commit,
        &staged.proposed.commit,
        &records,
        active.as_ref().map(|(_, _, meta)| meta),
    )
    .unwrap_or_else(|e| {
        log::warn!(target: "pidroid::jsbuild", "recording the installed changes: {e}");
        Vec::new()
    });
    let meta = GenMeta {
        base_commit: staged.base_commit.clone(),
        commit: staged.proposed.commit.clone(),
        interface: crate::agent::INTERFACE_VERSION,
        created_ms: now_ms,
        smoke: SmokeResults::from_steps(&report.smoke),
        snapshot_digest: hex(&pinned),
        description: cut_chars(staged.description.trim(), MAX_DESCRIPTION_CHARS),
        changes,
    };
    let id = store
        .install(&staged.proposed.overlay, meta)
        .map_err(write_failed)?;
    Ok((id, previous))
}

/// Runs `f` on a blocking thread.
pub(super) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, InstallError> + Send + 'static,
) -> Result<T, InstallError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| InstallError::Disk(format!("the task failed: {e}")))?
}

/// Installs the approved change `proposal_id` and restarts the runtime onto it once no turn runs; the new generation's id,
/// returned only after the restart. The approval is taken whatever happens, so a failed install frees the next proposal.
pub async fn install_snapshot(env: &InstallEnv, proposal_id: &str) -> Result<u64, InstallError> {
    let _one = env.lock.lock().await;
    let approved = env
        .proposals
        .take_approved()
        .ok_or(InstallError::NothingApproved)?;
    if approved.id != proposal_id {
        env.proposals.finish_approved(&approved.id);
        return Err(InstallError::NotWhatWasShown);
    }
    let (root, now, card) = (env.root.clone(), env.clock.now_ms(), approved.id.clone());
    let written = blocking(move || write_generation(&root, approved, now)).await;
    // Written or refused, the approval is used up. A process that dies before this line tries it again.
    env.proposals.finish_approved(&card);
    let (id, previous) = written.map_err(|e| match e {
        InstallError::StorageFull => InstallError::ApprovedNotSaved,
        e => e,
    })?;
    // From here a crash boots the new generation, once: `active` names it.
    let switched = switch_runtime(env, Some(id), previous).await;
    // Once the new generation stays, it is what the user chose, and a check an update left to repeat ([`super::reconcile`])
    // must not undo it. One that did not start is taken back, so the check still waits.
    if matches!(switched, Ok(()) | Err(InstallError::Stopped)) {
        super::reconcile::clear_deferred(&env.root);
    }
    switched.map(|()| id)
}

/// Waits for idle, then restarts onto what is active on disk. When that fails, puts `back` (the generation that ran
/// before) active again, parks `to` with the reason (when it was a generation), and restarts onto `back`.
pub(super) async fn switch_runtime(
    env: &InstallEnv,
    to: Option<u64>,
    back: Option<u64>,
) -> Result<(), InstallError> {
    if !env.host.when_idle().await {
        return Err(InstallError::Stopped);
    }
    let Err(failure) = env.host.restart_onto_active().await else {
        return Ok(());
    };
    let why = failure.reason;
    let retryable = failure.retryable;
    log::error!(target: "pidroid::jsbuild", "the runtime did not start on {to:?} (retryable: {retryable}): {why}");
    let root = env.root.clone();
    let reason = marked_cut(&why, 200);
    let parked = reason.clone();
    let reverted = blocking(move || {
        let store = GenerationStore::open(&root).map_err(disk)?;
        // A failure that is not the code's fault (a timeout, a full disk) must not set a good generation aside for good.
        if let Some(id) = to.filter(|_| !retryable) {
            if let Err(e) = store.park(id, &format!("it did not start: {parked}")) {
                log::warn!(target: "pidroid::jsbuild", "parking generation {id}: {e}");
            }
        }
        activate_back(&store, back).map_err(write_failed)
    })
    .await;
    if let Err(e) = reverted {
        return Err(InstallError::StuckAfterFailedStart(reason, e.to_string()));
    }
    match env.host.restart_onto_active().await {
        Ok(()) if retryable => Err(InstallError::StartFailedRetryable(reason)),
        Ok(()) => Err(InstallError::StartFailed(reason)),
        Err(again) => Err(InstallError::StuckAfterFailedStart(
            reason,
            marked_cut(&again.reason, 200),
        )),
    }
}

/// Makes generation `id` (`None`: the original code alone) the active one and restarts the runtime onto it once no turn
/// runs. A generation that is gone is [`InstallError::Gone`], a parked one [`InstallError::Parked`]; nothing changes then.
pub async fn set_generation(env: &InstallEnv, id: Option<u64>) -> Result<(), InstallError> {
    let _one = env.lock.lock().await;
    // An agent that closed may have handed the data directory to a restore or a new agent.
    if env.host.closed() {
        return Err(InstallError::Stopped);
    }
    if let Some(stale) = match id {
        Some(id) => super::retry::made_for_earlier(&env.root, id).await?,
        None => None,
    } {
        return super::retry::carry_forward(env, stale).await;
    }
    let root = env.root.clone();
    let previous = blocking(move || {
        let store = GenerationStore::open(&root).map_err(disk)?;
        let previous = store.active_generation();
        store.activate(id).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => InstallError::Gone,
            std::io::ErrorKind::InvalidInput => InstallError::Parked,
            _ => write_failed(e),
        })?;
        // What the user chose runs; a check an update left to repeat ([`super::reconcile`]) must not undo it.
        super::reconcile::clear_deferred(&root);
        Ok(previous)
    })
    .await?;
    if previous == id {
        return Ok(());
    }
    switch_runtime(env, id, previous).await
}

/// Every kept generation, oldest first, read without touching anything (the agent may be installing one).
pub fn list_generations(root: &Path) -> Vec<GenSummary> {
    GenerationStore::peek(root).map_or_else(Vec::new, |s| s.list())
}

/// [`set_generation`] when no agent runs: the same disk change, with no runtime to restart (the next start boots it).
pub fn set_generation_offline(root: &Path, id: Option<u64>) -> Result<(), InstallError> {
    let store = GenerationStore::open(root).map_err(disk)?;
    store.activate(id).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => InstallError::Gone,
        std::io::ErrorKind::InvalidInput => InstallError::Parked,
        _ => write_failed(e),
    })?;
    super::reconcile::clear_deferred(root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::SystemClock;
    use crate::jsbuild::candidate::CandidateReport;
    use crate::jsbuild::card::card as make_card;
    use crate::jsbuild::overlay::{hex_sha256, Overlay, OverlayEntry};
    use crate::jsbuild::proposal::Published;
    use crate::jsbuild::proposal::{ProposedCommit, StagedSource};
    use std::collections::VecDeque;
    use std::sync::Mutex;

    const COMMIT: &str = "abc123";

    /// A base on disk (`js/base`): `src/a.ts`, `src/b.ts` and a manifest.
    fn write_base(root: &Path) -> pidroid_bundle::Tree {
        // Opens (and so versions) `js/` and the overlay directory, as a boot does.
        GenerationStore::open(root).unwrap();
        let dir = root.join("js").join("base");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let files = [("src/a.ts", "a\n"), ("src/b.ts", "b\n")];
        let mut m = BaseManifest {
            files: Default::default(),
            build_commit: COMMIT.into(),
            repo_commit: COMMIT.into(),
            interface_version: crate::agent::INTERFACE_VERSION,
            rolldown: pidroid_bundle::ROLLDOWN_VERSION.into(),
            quickjs: "q".into(),
        };
        for (p, text) in files {
            std::fs::write(dir.join(p), text).unwrap();
            m.files.insert(p.into(), hex_sha256(text.as_bytes()));
        }
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
        read_base(root).unwrap().1
    }

    fn edit(base: &pidroid_bundle::Tree, path: &str, text: &str) -> Overlay {
        let mut o = Overlay::default();
        o.files.insert(
            path.into(),
            OverlayEntry::Edited {
                bytes: text.as_bytes().to_vec(),
                base_hash: hex_sha256(&base.files[path]),
            },
        );
        o
    }

    fn staged(overlay: Overlay, based_on: Option<u64>) -> StagedSource {
        StagedSource {
            id: crate::jsbuild::card::new_id().unwrap(),
            origin: Default::default(),
            description: "tidy a".into(),
            proposed: Arc::new(ProposedCommit::for_test(overlay)),
            based_on,
            base_commit: COMMIT.into(),
        }
    }

    /// What the host saw: the generation active on disk at each restart.
    #[derive(Default)]
    struct Fake {
        root: PathBuf,
        gate: Option<Arc<tokio::sync::Notify>>,
        idle_waits: Mutex<u32>,
        /// The agent is closing: `when_idle` answers `false`.
        closing: std::sync::atomic::AtomicBool,
        restarts: Mutex<Vec<Option<u64>>>,
        /// One answer per restart, then Ok.
        answers: Mutex<VecDeque<Result<(), RestartFailure>>>,
    }

    #[async_trait]
    impl InstallHost for Fake {
        async fn when_idle(&self) -> bool {
            *self.idle_waits.lock().unwrap() += 1;
            if let Some(g) = &self.gate {
                g.notified().await;
            }
            !self.closed()
        }
        fn closed(&self) -> bool {
            self.closing.load(std::sync::atomic::Ordering::SeqCst)
        }
        async fn restart_onto_active(&self) -> Result<(), RestartFailure> {
            let active = GenerationStore::peek(&self.root).and_then(|s| s.active_generation());
            self.restarts.lock().unwrap().push(active);
            self.answers.lock().unwrap().pop_front().unwrap_or(Ok(()))
        }
        async fn closing(&self) {
            std::future::pending().await
        }
        fn checker(&self) -> (Arc<dyn Evaluate>, DiskSpace) {
            unreachable!("every version here fits the base")
        }
    }

    fn env(root: &Path, host: Arc<Fake>) -> InstallEnv {
        InstallEnv {
            root: root.to_path_buf(),
            proposals: Arc::default(),
            host,
            clock: Arc::new(SystemClock),
            lock: Arc::default(),
        }
    }

    /// Shows `staged`'s card (built from a passed report) and records the user's Install; the card's id.
    fn approve(env: &InstallEnv, base: &pidroid_bundle::Tree, staged: StagedSource) -> String {
        let seq = env.proposals.stage(staged.clone()).unwrap();
        let report = CandidateReport::for_test_built(&staged);
        let diffs = tempfile::tempdir().unwrap();
        let c = make_card(&staged, base, base, &report, COMMIT, diffs.path()).unwrap();
        let id = c.id.clone();
        assert_eq!(
            env.proposals.publish(seq, c, report, |_| true),
            Ok(Published::Shown)
        );
        env.proposals.answer(&id, true, |_| true).unwrap();
        id
    }

    fn fake(root: &Path) -> Arc<Fake> {
        Arc::new(Fake {
            root: root.to_path_buf(),
            ..Default::default()
        })
    }

    /// A record of `entries`: `(commit, approved)`, the commit `None` for a dropped change.
    fn record(entries: &[(Option<&str>, &str)]) -> GenMeta {
        GenMeta {
            base_commit: COMMIT.into(),
            commit: COMMIT.into(),
            interface: 1,
            created_ms: 1,
            smoke: Default::default(),
            snapshot_digest: "d".into(),
            description: "d".into(),
            changes: entries
                .iter()
                .map(|(commit, approved)| Change {
                    commit: commit.map(Into::into),
                    approved: (*approved).into(),
                })
                .collect(),
        }
    }

    fn merged(chain: &[&str], records: &[&GenMeta], active: Option<&GenMeta>) -> GenMeta {
        let chain: Vec<String> = chain.iter().map(ToString::to_string).collect();
        let mut got = record(&[]);
        got.changes = merged_changes(&chain, records, active);
        got
    }

    /// The version that holds the commits need not be the one that runs: the original code may be on, or the version
    /// set aside.
    #[test]
    fn the_record_is_found_in_any_kept_version_newest_first() {
        let older = record(&[(None, "D"), (Some("x"), "older")]);
        let newer = record(&[(None, "D"), (Some("x"), "X"), (Some("y"), "Y")]);
        let unrelated = record(&[(None, "U"), (Some("u"), "U1")]);
        let want = record(&[(None, "D"), (Some("x"), "X"), (Some("z"), "z")]);
        let records = [&unrelated, &newer, &older];
        assert_eq!(merged(&["x", "z"], &records, None), want);
        assert_eq!(merged(&["x", "z"], &records, Some(&unrelated)), want);
    }

    #[test]
    fn dropped_changes_keep_their_order_when_a_commit_is_amended() {
        let was = record(&[
            (None, "D1"),
            (Some("x"), "X"),
            (None, "D2"),
            (Some("y"), "Y"),
        ]);
        let amend = |chain: &[&str]| merged(chain, &[&was], Some(&was));
        assert_eq!(
            amend(&["x2", "y"]),
            record(&[
                (None, "D1"),
                (Some("x2"), "x2"),
                (None, "D2"),
                (Some("y"), "Y")
            ])
        );
        assert_eq!(
            amend(&["x", "y2"]),
            record(&[
                (None, "D1"),
                (Some("x"), "X"),
                (None, "D2"),
                (Some("y2"), "y2")
            ])
        );
        // A commit added before a kept one.
        assert_eq!(
            amend(&["x", "n", "y"]),
            record(&[
                (None, "D1"),
                (Some("x"), "X"),
                (None, "D2"),
                (Some("n"), "n"),
                (Some("y"), "Y")
            ])
        );
    }

    #[test]
    fn read_base_repairs_a_damaged_embedded_base() {
        let root = tempfile::tempdir().unwrap();
        let installed = crate::jsbuild::install_base(root.path()).unwrap();
        let (first, _) = installed.manifest.files.iter().next().unwrap();
        let file = installed.dir.join(first);
        let original = std::fs::read(&file).unwrap();
        std::fs::write(&file, b"damaged").unwrap();
        let (_, tree) = read_base(root.path()).unwrap();
        assert_eq!(
            tree.files[first.as_str()],
            original,
            "built from the app's bytes"
        );
        assert_eq!(std::fs::read(&file).unwrap(), original);
    }

    #[tokio::test]
    async fn install_installs_the_shown_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let host = fake(dir.path());
        let env = env(dir.path(), host.clone());
        let overlay = edit(&base, "src/a.ts", "a changed\n");
        let id = approve(&env, &base, staged(overlay.clone(), None));
        // A check an update left to repeat: the install is the user's newer choice, so it goes.
        let waiting = dir.path().join("js/overlay/reconcile-deferred.json");
        std::fs::create_dir_all(waiting.parent().unwrap()).unwrap();
        std::fs::write(&waiting, r#"{"id":7,"attempts":1}"#).unwrap();
        let generation = install_snapshot(&env, &id).await.unwrap();
        assert!(!waiting.exists());
        assert_eq!(generation, 1);
        let (active, installed, meta) =
            GenerationStore::peek(dir.path()).unwrap().active().unwrap();
        assert_eq!((active, installed.digest()), (1, overlay.digest()));
        assert_eq!(meta.snapshot_digest, hex(&overlay.digest()));
        assert_eq!(
            (meta.description.as_str(), meta.base_commit.as_str()),
            ("tidy a", COMMIT)
        );
        assert_eq!(meta.smoke.results.len(), 1);
        // The restart ran once, with the generation already active: a crash before it boots the new one.
        assert_eq!(*host.restarts.lock().unwrap(), vec![Some(1)]);
        // The passed candidate's build is in the cache under the tree's key: the restart builds nothing.
        let tree = overlay.apply(&base).unwrap();
        let key = CacheKey {
            tree_hash: pidroid_bundle::tree_hash(&tree),
            rolldown: pidroid_bundle::ROLLDOWN_VERSION.into(),
            quickjs: "q".into(),
            interface: crate::agent::INTERFACE_VERSION,
        };
        let cache = BytecodeCache::open(&dir.path().join("js/cache")).unwrap();
        assert_eq!(cache.get(&key).unwrap().entry, vec![1, 2, 3]);
        // The approval was consumed.
        assert!(env.proposals.approved_id().is_none());
    }

    #[tokio::test]
    async fn install_waits_for_idle_with_the_generation_already_written() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let gate = Arc::new(tokio::sync::Notify::new());
        let host = Arc::new(Fake {
            root: dir.path().to_path_buf(),
            gate: Some(gate.clone()),
            ..Default::default()
        });
        let env = Arc::new(env(dir.path(), host.clone()));
        let id = approve(&env, &base, staged(edit(&base, "src/a.ts", "x\n"), None));
        let running = {
            let env = env.clone();
            tokio::spawn(async move { install_snapshot(&env, &id).await })
        };
        // Waiting for idle: the generation is on disk, the runtime has not been touched.
        while *host.idle_waits.lock().unwrap() == 0 {
            tokio::task::yield_now().await;
        }
        assert!(host.restarts.lock().unwrap().is_empty());
        assert_eq!(
            GenerationStore::peek(dir.path())
                .unwrap()
                .active_generation(),
            Some(1)
        );
        assert!(!running.is_finished());
        gate.notify_one();
        assert_eq!(running.await.unwrap(), Ok(1));
        assert_eq!(host.restarts.lock().unwrap().len(), 1);
    }

    /// An install that fails still takes the approval, so the next proposal can be staged.
    #[tokio::test]
    async fn a_failed_install_frees_the_slot() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let host = fake(dir.path());
        let env = env(dir.path(), host.clone());
        // Another generation became active after the card was made: stale.
        let overlay = edit(&base, "src/a.ts", "x\n");
        let id = approve(&env, &base, staged(overlay.clone(), None));
        GenerationStore::open(dir.path())
            .unwrap()
            .install(
                &edit(&base, "src/b.ts", "y\n"),
                GenMeta {
                    base_commit: COMMIT.into(),
                    commit: COMMIT.into(),
                    interface: 1,
                    created_ms: 1,
                    smoke: Default::default(),
                    snapshot_digest: "d".into(),
                    description: "other".into(),
                    changes: Vec::new(),
                },
            )
            .unwrap();
        assert!(env.proposals.approved_id().is_some());
        assert_eq!(install_snapshot(&env, &id).await, Err(InstallError::Stale));
        assert!(env.proposals.approved_id().is_none());
        assert!(host.restarts.lock().unwrap().is_empty());
        // Nothing of the stale change was written, and a new proposal can be staged.
        assert_eq!(list_generations(dir.path()).len(), 1);
        assert!(env.proposals.stage(staged(overlay, Some(1))).is_ok());
        // A second attempt finds nothing.
        assert_eq!(
            install_snapshot(&env, &id).await,
            Err(InstallError::NothingApproved)
        );
    }

    #[tokio::test]
    async fn a_report_of_another_snapshot_installs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let env = env(dir.path(), fake(dir.path()));
        let shown = staged(edit(&base, "src/a.ts", "shown\n"), None);
        let seq = env.proposals.stage(shown.clone()).unwrap();
        let report = CandidateReport::for_test_built(&shown);
        let diffs = tempfile::tempdir().unwrap();
        let c = make_card(&shown, &base, &base, &report, COMMIT, diffs.path()).unwrap();
        let id = c.id.clone();
        // The approval pairs the card's staged snapshot with a report of another: never installed.
        let other = staged(edit(&base, "src/a.ts", "other\n"), None);
        assert_eq!(
            env.proposals
                .publish(seq, c, CandidateReport::for_test_built(&other), |_| true),
            Ok(Published::Shown)
        );
        env.proposals.answer(&id, true, |_| true).unwrap();
        assert_eq!(
            install_snapshot(&env, &id).await,
            Err(InstallError::NotWhatWasShown)
        );
        assert!(list_generations(dir.path()).is_empty());
        assert!(env.proposals.approved_id().is_none());
    }

    #[tokio::test]
    async fn a_start_that_fails_goes_back_and_parks_the_generation() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let host = fake(dir.path());
        host.answers.lock().unwrap().push_back(Err(RestartFailure {
            reason: "the module threw".into(),
            retryable: false,
        }));
        let env = env(dir.path(), host.clone());
        let id = approve(&env, &base, staged(edit(&base, "src/a.ts", "x\n"), None));
        let err = install_snapshot(&env, &id).await.unwrap_err();
        assert_eq!(err, InstallError::StartFailed("the module threw".into()));
        assert!(err.to_string().contains("went back"), "{err}");
        // The disk is back on the base, the failed generation is kept and set aside with the reason, and the runtime
        // was restarted a second time, onto the base.
        let gens = list_generations(dir.path());
        assert_eq!(gens.len(), 1);
        assert!(!gens[0].active);
        assert!(gens[0]
            .parked
            .as_deref()
            .unwrap()
            .contains("the module threw"));
        assert_eq!(*host.restarts.lock().unwrap(), vec![Some(1), None]);
    }

    #[tokio::test]
    async fn a_retryable_start_failure_goes_back_without_parking() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let host = fake(dir.path());
        let env = env(dir.path(), host.clone());
        let id = approve(&env, &base, staged(edit(&base, "src/a.ts", "x\n"), None));
        install_snapshot(&env, &id).await.unwrap();
        set_generation(&env, None).await.unwrap();
        host.answers.lock().unwrap().push_back(Err(RestartFailure {
            reason: "the converter timed out".into(),
            retryable: true,
        }));
        let err = set_generation(&env, Some(1)).await.unwrap_err();
        assert_eq!(
            err,
            InstallError::StartFailedRetryable("the converter timed out".into())
        );
        let gens = list_generations(dir.path());
        assert_eq!(gens[0].parked, None, "a transient failure parks nothing");
        assert!(!gens[0].active, "the disk is back on the base");
        // It can be turned on again.
        set_generation(&env, Some(1)).await.unwrap();
        assert!(list_generations(dir.path())[0].active);
    }

    #[tokio::test]
    async fn an_install_that_does_not_start_keeps_the_waiting_check() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let host = fake(dir.path());
        let env = env(dir.path(), host.clone());
        let id = approve(&env, &base, staged(edit(&base, "src/a.ts", "x\n"), None));
        let waiting = dir.path().join("js/overlay/reconcile-deferred.json");
        std::fs::create_dir_all(waiting.parent().unwrap()).unwrap();
        std::fs::write(&waiting, r#"{"id":7,"attempts":1}"#).unwrap();
        host.answers.lock().unwrap().push_back(Err(RestartFailure {
            reason: "the converter timed out".into(),
            retryable: true,
        }));
        install_snapshot(&env, &id).await.unwrap_err();
        assert!(waiting.exists());
    }

    #[tokio::test]
    async fn rollback_to_base_and_to_an_older_generation() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let host = fake(dir.path());
        let env = env(dir.path(), host.clone());
        let id = approve(&env, &base, staged(edit(&base, "src/a.ts", "one\n"), None));
        install_snapshot(&env, &id).await.unwrap();
        let id = approve(
            &env,
            &base,
            staged(edit(&base, "src/a.ts", "two\n"), Some(1)),
        );
        assert_eq!(install_snapshot(&env, &id).await, Ok(2));
        // To the original code.
        set_generation(&env, None).await.unwrap();
        assert_eq!(
            GenerationStore::peek(dir.path())
                .unwrap()
                .active_generation(),
            None
        );
        // To an older generation.
        set_generation(&env, Some(1)).await.unwrap();
        assert_eq!(
            GenerationStore::peek(dir.path())
                .unwrap()
                .active()
                .unwrap()
                .0,
            1
        );
        assert_eq!(
            *host.restarts.lock().unwrap(),
            vec![Some(1), Some(2), None, Some(1)]
        );
        // The same one again changes nothing; a generation that is gone is refused.
        set_generation(&env, Some(1)).await.unwrap();
        assert_eq!(host.restarts.lock().unwrap().len(), 4);
        assert_eq!(set_generation(&env, Some(9)).await, Err(InstallError::Gone));
        // A parked one is refused.
        GenerationStore::open(dir.path())
            .unwrap()
            .park(2, "no")
            .unwrap();
        assert_eq!(
            set_generation(&env, Some(2)).await,
            Err(InstallError::Parked)
        );
        assert_eq!(host.restarts.lock().unwrap().len(), 4);
    }

    /// Rolling back to the base works when `active` names a directory that is gone.
    #[tokio::test]
    async fn rollback_works_when_the_active_directory_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let env = env(dir.path(), fake(dir.path()));
        let id = approve(&env, &base, staged(edit(&base, "src/a.ts", "one\n"), None));
        install_snapshot(&env, &id).await.unwrap();
        std::fs::remove_dir_all(dir.path().join("js/overlay/1")).unwrap();
        set_generation(&env, None).await.unwrap();
        assert_eq!(
            GenerationStore::peek(dir.path())
                .unwrap()
                .active_generation(),
            None
        );
    }

    /// With no agent, the rollback is the disk change alone.
    #[test]
    fn offline_rollback_changes_the_disk_only() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_base(dir.path());
        let store = GenerationStore::open(dir.path()).unwrap();
        store
            .install(
                &edit(&base, "src/a.ts", "one\n"),
                GenMeta {
                    base_commit: COMMIT.into(),
                    commit: COMMIT.into(),
                    interface: 1,
                    created_ms: 1,
                    smoke: Default::default(),
                    snapshot_digest: "d".into(),
                    description: "one".into(),
                    changes: Vec::new(),
                },
            )
            .unwrap();
        drop(store);
        set_generation_offline(dir.path(), None).unwrap();
        assert!(!list_generations(dir.path())[0].active);
        set_generation_offline(dir.path(), Some(1)).unwrap();
        assert!(list_generations(dir.path())[0].active);
        assert_eq!(
            set_generation_offline(dir.path(), Some(5)),
            Err(InstallError::Gone)
        );
    }
}
