//! APK-update reconciliation: on the first start after an APK update brings a new base, the commits the active
//! overlay generation was installed from are replayed onto the new shipped commit, and the result is checked and
//! installed before anything boots. Design: `docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md`
//! section 4.
//!
//! The replay runs in Rust's own store ([`super::repo::store_dir`]), which the start's seeding has already given the
//! new shipped pack. The commits are those after the generation's shipped commit ([`GenMeta::base_commit`]) up to the
//! commit it was installed from ([`GenMeta::commit`]), along first parents, oldest first; each is cherry-picked onto
//! the new shipped commit in turn ([`git::cherry_pick`]):
//!
//! - a commit whose change the new base already has becomes empty and is dropped;
//! - a conflict, or a merge commit in the chain, stops the replay: the new base boots alone and the Inbox names the
//!   commit and its files ([`Outcome::Conflict`]);
//! - a replayed change that names a host function this version has lost ([`super::host_compat`]) is a failure.
//!
//! A newer interface version on the new base does not by itself stop a replay: the check decides. An older one (a
//! backup restored under an older PiDroid) is a failure, since nothing lists what that version lacks.
//!
//! A clean replay's last commit gives the **candidate tree** (its `runtime-js/src` against the new shipped commit's,
//! [`super::proposal::commit_overlay`]), which is built, compiled and smoke tested ([`evaluate_candidate`]) before it
//! boots. If it passes it becomes a new generation with no new approval (spec decision D5), and the replayed commits are
//! added to the user's working copy under the ref `refs/pidroid/rebased/<12 hex of the new shipped commit>`
//! ([`repo::add_rebased`]), which the Inbox names. If it fails, the base boots alone and the Inbox says why
//! ([`Outcome::Failed`]): no part of a failing combination runs.
//!
//! What gets written, in this order, so a start that is cut off anywhere reruns cleanly:
//!
//! 1. the replayed commits, in the store (a replay of the same commits onto the same base writes the same commits);
//! 2. the replayed commits and their ref in the working copy, when it is a repository Rust may add files to (a failure
//!    here is logged and changes nothing else), and a notice record (`<data>/js/overlay/reconcile-notice.json`) that the
//!    Inbox item is still owed;
//! 3. the candidate as a new generation on the new shipped commit, and the active one ([`GenerationStore::install`]: the
//!    generation is written and synced, then `active` is flipped, last);
//! 4. the old generation, parked.
//!
//! A cut before the flip leaves the old generation active on its old base commit, so the next start does it all again
//! (the unflipped directory is swept by [`GenerationStore::open`]); a cut after the flip finds the new generation active
//! on the new base, and nothing is left to do but the item. The old generation is parked last, so it is never parked
//! while it is the only thing the user has.
//!
//! A check that could not run (the converter timed out or was killed, the disk is full, the sandbox could not start:
//! [`CandidateReport::retryable`]; the store could not be read from disk) says nothing about the code, so it parks
//! nothing and files no item: the original code boots for this start (`active` is cleared, and a record names the
//! generation, [`DEFERRED_FILE`]), and the next start puts the generation back and checks again. A failed start
//! counts as a try when the last counted one is at least [`DEFERRED_SPACING_MS`] old and storage is not low; one
//! whose build was refused for want of memory was never tried and never counts. At
//! [`DEFERRED_TRIES`] tries the
//! check is given up: the generation is parked and the Inbox says so
//! ([`UpdateNotice::Unchecked`]), so a phone that can never run it does not build a candidate at every start.
//!
//! Reconciliation is not a boot: it never counts for the boot watchdog ([`super::watchdog`]) and files no watchdog
//! notice. A failed evaluation sets the generation aside by itself, so the watchdog meets the base (or a new generation,
//! whose first real boot it counts as usual).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use gix::ObjectId;
use pidroid_bundle::Tree;
use serde::{Deserialize, Serialize};

use super::cache::{BytecodeCache, CacheKey, CachedBuild};
use super::candidate::{evaluate_candidate, CandidateEnv, CandidateReport};
use super::card::cut_chars;
use super::generations::{replace_atomic, Change, GenMeta, GenerationStore, SmokeResults};
use super::git::{self, GitError, Picked};
use super::host_compat::{retired_call, RETIRED_HOST_FUNCTIONS};
use super::overlay::Overlay;
use super::proposal::{
    commit_overlay, first_line, OverlayFailure, ProposedCommit, StagedSource, MAX_MESSAGES,
};
use super::repo::{self, RebasedReport};
use super::source::{install_base, install_base_unseeded, BaseManifest, BaseTree};
use crate::broker::Clock;
use crate::disk_space::DiskSpace;

/// Most paths a notice names.
const NOTICE_PATHS: usize = 20;
/// The notice record: the Inbox item reconciliation owes, until it is filed.
const NOTICE_FILE: &str = "reconcile-notice.json";
/// The generation whose check could not run, to be checked again at the next start.
const DEFERRED_FILE: &str = "reconcile-deferred.json";
/// The starts that try a check before it is given up.
const DEFERRED_TRIES: u32 = 3;

/// How long after a counted try the next failed check counts: the agent can start several times within minutes.
const DEFERRED_SPACING_MS: u64 = 6 * 60 * 60 * 1000;
/// Most commits replayed.
pub(super) const MAX_COMMITS: usize = 1000;

/// The reasons a generation is set aside with when the update's reconciliation replaced it: it did not fail, and
/// [`replaced_by`] reads them back. Data written by earlier releases holds them, so their wording stays.
const PART_OF_PIDROID: &str = "all of its changes are now part of PiDroid";
const CARRIED_OUTSIDE_CODE: &str =
    "its changes are carried over, and none of them is to PiDroid's code";
const CARRIED_INTO_PREFIX: &str = "it was made for the earlier PiDroid; generation ";
const CARRIED_INTO_SUFFIX: &str = " carries its changes forward";

/// What became of a generation the reconciliation replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replaced {
    /// Generation `.0` holds its changes.
    CarriedInto(u64),
    PartOfPiDroid,
    /// Its commits were carried over, and none of them changes PiDroid's own code.
    CarriedOutsideCode,
}

/// Reads a set-aside reason: `Some` when the generation was replaced, `None` when it failed (or could not be checked).
pub fn replaced_by(reason: &str) -> Option<Replaced> {
    match reason {
        PART_OF_PIDROID => Some(Replaced::PartOfPiDroid),
        CARRIED_OUTSIDE_CODE => Some(Replaced::CarriedOutsideCode),
        _ => reason
            .strip_prefix(CARRIED_INTO_PREFIX)?
            .strip_suffix(CARRIED_INTO_SUFFIX)?
            .parse()
            .ok()
            .map(Replaced::CarriedInto),
    }
}

fn carried_into(id: u64) -> String {
    format!("{CARRIED_INTO_PREFIX}{id}{CARRIED_INTO_SUFFIX}")
}

/// The reason a generation is set aside with after a replay that did not produce a working version; `None` for the
/// other outcomes.
pub(super) fn failure_reason(outcome: &Outcome) -> Option<String> {
    match outcome {
        Outcome::Conflict { .. } => {
            Some("its changes clash with changes made in the new PiDroid".into())
        }
        Outcome::Failed(why) => Some(cut_chars(
            &format!("it did not work with the updated PiDroid: {why}"),
            200,
        )),
        Outcome::Applied | Outcome::Deferred(_) => None,
    }
}

/// Whether the overlay of the generation `meta` runs on `base` as it is; otherwise its commits are replayed first.
pub(super) fn fits(meta: &GenMeta, overlay: &Overlay, base: &BaseManifest) -> bool {
    meta.base_commit == base.repo_commit && overlay.validate(base).is_ok()
}

/// Evaluates a candidate tree. [`CandidateEnv`] is the real one; tests answer without building.
#[async_trait]
pub trait Evaluate: Send + Sync {
    async fn evaluate(
        &self,
        staged: &StagedSource,
        store: &GenerationStore,
        base_commit: &str,
        base: &Tree,
    ) -> CandidateReport;
}

#[async_trait]
impl Evaluate for CandidateEnv {
    async fn evaluate(
        &self,
        staged: &StagedSource,
        store: &GenerationStore,
        base_commit: &str,
        base: &Tree,
    ) -> CandidateReport {
        evaluate_candidate(self, staged, store, base_commit, base).await
    }
}

/// What reconciliation works with.
pub struct ReconcileEnv {
    /// The data directory's root.
    pub root: PathBuf,
    pub store: Arc<GenerationStore>,
    pub evaluator: Arc<dyn Evaluate>,
    pub clock: Arc<dyn Clock>,
    /// With storage low a failed replay or check is [`Outcome::Deferred`]: a full disk fails them too.
    pub disk: DiskSpace,
}

/// What became of the installed commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// They were replayed onto the new base (or the new base already has all of them), and what they change in
    /// PiDroid's code passed its check.
    Applied,
    /// `commit` (40 hex digits, the user's own commit) does not apply to the new base: its change conflicts in `paths`
    /// (from the repository's root), or it is a merge commit. Nothing of the replay runs.
    Conflict { commit: String, paths: Vec<String> },
    /// The replay or its check failed; the reason is for the user. Nothing of the replay runs.
    Failed(String),
    /// The check could not run (not the code's fault): nothing is set aside, and the next start checks again.
    Deferred(String),
}

/// The result of [`reconcile`]. The replayed commits are in the store; nothing else is written yet.
#[derive(Debug)]
pub struct Reconciled {
    pub outcome: Outcome,
    /// The replayed commits on the new base, parents first (40 hex digits each). Empty unless `Applied`, and empty
    /// then when the new base already has every change.
    pub replayed: Vec<String>,
    /// The overlay the last replayed commit installs, against the new base. Empty unless `Applied`.
    pub overlay: Overlay,
    /// The first line of the conflicting commit's message (`Conflict` only). Untrusted text.
    pub subject: String,
    /// The files the installed generation changes, from the repository's root (`runtime-js/src/...`), which the item of
    /// a `Failed` outcome names.
    pub edited: Vec<String>,
    /// The passing evaluation of `overlay` (its bytecode is cached by the install); none when nothing was built.
    pub candidate: Option<CandidateReport>,
    /// The record of the replayed version's changes ([`GenMeta::changes`]). Empty unless `replayed` has commits.
    pub changes: Vec<Change>,
    /// A `Deferred` check that was never tried (no memory for its build): it does not count
    /// towards giving the check up.
    pub untried: bool,
}

/// What a replay in the store came to, before any check.
enum Replay {
    /// Every commit was already in the new base (or there were none).
    Nothing,
    /// The new commits, parents first, and the overlay of the last one.
    Commits {
        commits: Vec<ObjectId>,
        overlay: Overlay,
        messages: Vec<String>,
        outside_src: usize,
        changes: Vec<Change>,
    },
    Conflict {
        commit: ObjectId,
        subject: String,
        paths: Vec<String>,
    },
    Failed(String),
    Deferred(String),
}

/// A git failure while replaying: a disk error is a check that could not run; anything else is a failure, in words.
fn replay_error(what: &str, e: GitError) -> Replay {
    match e {
        GitError::Io(e) => Replay::Deferred(format!("{what}: {e}")),
        GitError::TooLarge => Replay::Failed(format!(
            "{what}: they are too large to carry over (at most {MAX_COMMITS} commits, {} files and folders changed \
             in one commit, and 64 MiB of changes)",
            git::MAX_WALK_ENTRIES
        )),
        GitError::NotFound => Replay::Failed(format!("{what}: part of their history is missing")),
        e => Replay::Failed(format!("{what}: {e}")),
    }
}

fn parse_id(hex: &str) -> Option<ObjectId> {
    (hex.len() == 40)
        .then(|| ObjectId::from_hex(hex.as_bytes()).ok())
        .flatten()
}

/// The conflict of `commit`: its first line, and `paths` or, when none are given, the files it changes against its
/// first parent.
fn conflict_of(store: &gix::Repository, commit: ObjectId, paths: Option<Vec<String>>) -> Replay {
    let read = (|| -> Result<(String, Vec<String>), GitError> {
        let c = git::read_commit(store, commit)?;
        let paths = match (paths, c.parents.first()) {
            (Some(p), _) => p,
            (None, Some(parent)) => git::changed_paths(store, *parent, commit)?,
            (None, None) => Vec::new(),
        };
        Ok((first_line(&c.message), paths))
    })();
    match read {
        Ok((subject, paths)) => Replay::Conflict {
            commit,
            subject,
            paths,
        },
        Err(e) => replay_error("PiDroid could not read your commits", e),
    }
}

/// What cherry-picking a chain of commits made.
pub(super) struct Picks {
    /// The new commits, parents first.
    pub commits: Vec<ObjectId>,
    /// Each commit of the chain, with what it became (`None`: the base it was picked onto has its change).
    pub picks: Vec<(ObjectId, Option<ObjectId>)>,
}

/// Why a chain could not be picked.
pub(super) enum PickStop {
    Conflict {
        commit: ObjectId,
        paths: Vec<String>,
    },
    /// The chain holds this merge commit.
    Merge(ObjectId),
    Git(GitError),
}

/// Cherry-picks `chain` (oldest first) onto `onto` in `repo`, each commit onto the one before it, leaving out those
/// that become empty. Moves no ref.
pub(super) fn pick_chain(
    repo: &gix::Repository,
    chain: &[ObjectId],
    onto: ObjectId,
) -> Result<Picks, PickStop> {
    let mut at = onto;
    let mut commits = Vec::new();
    let mut picks = Vec::new();
    for c in chain {
        match git::cherry_pick(repo, *c, at) {
            Ok(Picked::Commit(new)) => {
                picks.push((*c, Some(new)));
                commits.push(new);
                at = new;
            }
            Ok(Picked::Empty) => picks.push((*c, None)),
            Ok(Picked::Conflict { paths }) => return Err(PickStop::Conflict { commit: *c, paths }),
            Err(GitError::MergeCommit(id)) => return Err(PickStop::Merge(id)),
            Err(e) => return Err(PickStop::Git(e)),
        }
    }
    Ok(Picks { commits, picks })
}

/// Replays the generation `old` onto the new shipped commit of `manifest` in the store at `store_path`. `retired` is
/// the host functions the replayed code must not name.
fn replay(store_path: &Path, old: &GenMeta, manifest: &BaseManifest, retired: &[&str]) -> Replay {
    let Some(onto) = parse_id(&manifest.repo_commit) else {
        return Replay::Failed("the new version of PiDroid does not name its source commit".into());
    };
    let (Some(from), Some(tip)) = (parse_id(&old.base_commit), parse_id(&old.commit)) else {
        return Replay::Failed(
            "PiDroid has no record of the commit your installed changes came from".into(),
        );
    };
    let store = match git::open_isolated(store_path) {
        Ok(s) => s,
        Err(e) => return replay_error("PiDroid could not open its own copy of its source", e),
    };
    // The new shipped commit comes from the pack this start's seeding adds to the store. Without it (the seeding did not
    // finish: a full disk) the check cannot run, and the next start's seeding tries again. The user's own commits are
    // not checked here: nothing adds them back to the store later, so their absence is a failure, reported below.
    match git::read_commit(&store, onto) {
        Ok(_) => {}
        Err(GitError::NotFound) => {
            return Replay::Deferred("PiDroid's copy of its new source is not ready".into())
        }
        Err(e) => return replay_error("PiDroid could not read its new source", e),
    }
    let chain = match git::first_parent_chain(&store, from, tip, MAX_COMMITS) {
        Ok(c) => c,
        Err(GitError::MergeCommit(id)) => return conflict_of(&store, id, None),
        Err(e) => return replay_error("PiDroid could not read your commits", e),
    };
    if chain.is_empty() {
        return Replay::Nothing;
    }
    if old.interface > manifest.interface_version {
        return Replay::Failed("they were made on a newer version of PiDroid".into());
    }
    let Picks { commits, picks } = match pick_chain(&store, &chain, onto) {
        Ok(p) => p,
        Err(PickStop::Conflict { commit, paths }) => {
            return conflict_of(&store, commit, Some(paths))
        }
        Err(PickStop::Merge(id)) => return conflict_of(&store, id, None),
        Err(PickStop::Git(e)) => {
            return replay_error("PiDroid could not carry your commits over", e)
        }
    };
    if commits.is_empty() {
        return Replay::Nothing;
    }
    let mut messages = Vec::new();
    for id in commits.iter().rev().take(MAX_MESSAGES) {
        match git::read_commit(&store, *id) {
            Ok(c) => messages.push(first_line(&c.message)),
            Err(e) => return replay_error("PiDroid could not read the carried-over commits", e),
        }
    }
    messages.reverse();
    let (overlay, outside_src) =
        match commit_overlay(&store, onto, commits[commits.len() - 1], &manifest.files) {
            Ok(o) => o,
            Err(OverlayFailure::Git { error, .. }) => {
                return replay_error("PiDroid could not read the carried-over code", error)
            }
            Err(OverlayFailure::Refused(why)) => {
                return Replay::Failed(format!("the carried-over code cannot be installed: {why}"))
            }
        };
    if let Err(e) = overlay.validate(manifest) {
        return Replay::Failed(format!("the carried-over code cannot be installed: {e}"));
    }
    if let Some((path, name)) = retired_call(&overlay, retired) {
        return Replay::Failed(format!(
            "your change to {path} calls {name}, which this version of PiDroid no longer has"
        ));
    }
    Replay::Commits {
        commits,
        overlay,
        messages,
        outside_src,
        changes: carried_changes(old, &picks),
    }
}

/// The record of the version that `picks` (each commit of `old`, oldest first, with what it became) makes. The changes
/// an earlier update dropped, which `old` records but has no commit for, stay where they were.
fn carried_changes(old: &GenMeta, picks: &[(ObjectId, Option<ObjectId>)]) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut recorded = old.changes.iter().peekable();
    for (from, to) in picks {
        let from = from.to_string();
        while let Some(dropped) = recorded.next_if(|c| c.commit.is_none()) {
            changes.push(dropped.clone());
        }
        recorded.next_if(|c| c.commit.as_deref() == Some(from.as_str()));
        changes.push(Change {
            commit: to.map(|id| id.to_string()),
            approved: old.approved_for(&from),
        });
    }
    changes.extend(recorded.filter(|c| c.commit.is_none()).cloned());
    changes
}

/// Replays the commits of the generation `old` (whose overlay is `overlay`) onto `new_base` and checks the result. Builds
/// and smoke tests what the replayed commits change in `runtime-js/src` as one tree. Writes only the replayed commits,
/// to the store.
pub async fn reconcile(
    env: &ReconcileEnv,
    old: &GenMeta,
    overlay: &Overlay,
    new_base: &BaseTree,
) -> Reconciled {
    let mut rec = Reconciled {
        outcome: Outcome::Applied,
        replayed: Vec::new(),
        overlay: Overlay::default(),
        subject: String::new(),
        edited: overlay
            .files
            .keys()
            .map(|p| format!("runtime-js/{p}"))
            .collect(),
        candidate: None,
        changes: Vec::new(),
        untried: false,
    };
    let (store_path, meta, manifest) = (
        repo::store_dir(&env.root),
        old.clone(),
        new_base.manifest.clone(),
    );
    let replayed = tokio::task::spawn_blocking(move || {
        replay(&store_path, &meta, &manifest, RETIRED_HOST_FUNCTIONS)
    })
    .await
    .unwrap_or_else(|e| Replay::Deferred(format!("the replay did not finish: {e}")));
    let (commits, candidate, messages, outside_src, changes) = match replayed {
        Replay::Nothing => return rec,
        Replay::Conflict {
            commit,
            subject,
            paths,
        } => {
            rec.outcome = Outcome::Conflict {
                commit: commit.to_string(),
                paths,
            };
            rec.subject = subject;
            return rec;
        }
        Replay::Failed(why) => {
            rec.outcome = Outcome::Failed(why);
            return rec;
        }
        Replay::Deferred(why) => {
            rec.outcome = Outcome::Deferred(why);
            return rec;
        }
        Replay::Commits {
            commits,
            overlay,
            messages,
            outside_src,
            changes,
        } => (commits, overlay, messages, outside_src, changes),
    };
    let tip = commits.last().expect("a replay with commits").to_string();
    if !candidate.files.is_empty() {
        let proposed = ProposedCommit {
            unlisted_commits: commits.len().saturating_sub(messages.len()),
            digest: candidate.digest(),
            overlay: candidate.clone(),
            commit: tip.clone(),
            messages,
            outside_src,
        };
        match evaluate(env, old, proposed, new_base).await {
            Ok(report) => rec.candidate = Some(report),
            Err(Failure::NoMemory(why)) => {
                rec.outcome = Outcome::Deferred(why);
                rec.untried = true;
                return rec;
            }
            Err(Failure::Transient(why)) => {
                rec.outcome = Outcome::Deferred(why);
                return rec;
            }
            Err(Failure::Code(why)) => {
                rec.outcome = Outcome::Failed(why);
                return rec;
            }
        }
    }
    rec.replayed = commits.iter().map(ObjectId::to_string).collect();
    rec.overlay = candidate;
    rec.changes = changes;
    rec
}

/// Why a candidate did not pass.
enum Failure {
    /// The code failed to build or start on the new base.
    Code(String),
    /// The check could not run.
    Transient(String),
    /// The check's build was not started, for want of memory.
    NoMemory(String),
}

/// The evaluation of `proposed` on `new_base`: the passing report, or the failure in plain words.
async fn evaluate(
    env: &ReconcileEnv,
    old: &GenMeta,
    proposed: ProposedCommit,
    new_base: &BaseTree,
) -> Result<CandidateReport, Failure> {
    let base_tree = new_base.load_tree_verified().map_err(|e| {
        Failure::Transient(format!(
            "PiDroid could not read its new code to check your changes: {e}"
        ))
    })?;
    // Built on the generation that is active now (the old one), against the new base: what `is_current` asks.
    let staged = StagedSource {
        id: String::new(),
        origin: Default::default(),
        description: old.description.clone(),
        proposed: Arc::new(proposed),
        based_on: env.store.active_generation(),
        base_commit: new_base.manifest.repo_commit.clone(),
    };
    let report = env
        .evaluator
        .evaluate(
            &staged,
            &env.store,
            &new_base.manifest.repo_commit,
            &base_tree,
        )
        .await;
    if report.passed {
        Ok(report)
    } else {
        let text = report
            .failure_text()
            .unwrap_or_else(|| "the check did not pass".to_string());
        let text = cut_chars(&text, 300);
        Err(if report.memory_refused {
            Failure::NoMemory(text)
        } else if report.retryable {
            Failure::Transient(text)
        } else {
            Failure::Code(text)
        })
    }
}

/// The Inbox item an update owes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum UpdateNotice {
    /// The installed commits were carried over and run on the new version.
    Applied {
        /// The new shipped commit.
        base: String,
        /// The name, under `refs/pidroid/rebased/`, of the ref that holds the carried-over commits
        /// ([`repo::add_rebased`]).
        rebased: String,
        /// The newest carried-over commit (40 hex digits), which the version that holds the changes is at.
        #[serde(default)]
        tip: String,
    },
    /// `commit` conflicts with the new version in `paths`; the base runs alone.
    Conflict {
        base: String,
        commit: String,
        /// The set-aside version that holds the changes.
        #[serde(default)]
        generation: u64,
        /// The first line of `commit`'s message.
        subject: String,
        paths: Vec<String>,
    },
    /// The check could not run at any of [`DEFERRED_TRIES`] tries, so it was given up; the base runs alone.
    Unchecked {
        base: String,
        /// The files the installed changes edit.
        paths: Vec<String>,
    },
    /// The carried-over code did not work, or could not be made, for `reason`; the base runs alone.
    Failed {
        base: String,
        reason: String,
        /// The files the installed changes edit.
        paths: Vec<String>,
    },
}

/// What the user is told, once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartReport {
    /// The Inbox item, when there is one.
    pub notice: Option<UpdateNotice>,
    /// The generation the replayed commits became, when there is one (not in the notice record, which is written first).
    #[serde(skip)]
    pub generation: Option<u64>,
}

impl StartReport {
    /// Whether the user gets an Inbox item.
    pub fn notice_needed(&self) -> bool {
        self.notice.is_some()
    }

    /// The item's detail, as the Inbox reads it (`crate::ui::inbox`): `result` (`applied`, `conflict` or `failed`),
    /// `base` (12 hex digits of the new shipped commit) and, by result, `rebased` (the ref's name under
    /// `refs/pidroid/rebased/`), `subject`, `reason`, `files` (at most
    /// [`NOTICE_PATHS`]) and `count`.
    pub fn notice_detail(&self) -> Option<serde_json::Value> {
        let short = |base: &str| repo::rebased_name(base);
        let files = |paths: &[String]| -> Vec<String> {
            paths.iter().take(NOTICE_PATHS).cloned().collect()
        };
        Some(match self.notice.as_ref()? {
            UpdateNotice::Applied { base, rebased, tip } => serde_json::json!({
                "result": "applied",
                "base": short(base),
                "rebased": rebased,
                "tip": tip,
            }),
            UpdateNotice::Conflict {
                base,
                generation,
                subject,
                paths,
                ..
            } => serde_json::json!({
                "result": "conflict",
                "base": short(base),
                "generation": generation,
                "subject": subject,
                "files": files(paths),
                "count": paths.len(),
            }),
            UpdateNotice::Unchecked { base, paths } => serde_json::json!({
                "result": "unchecked",
                "base": short(base),
                "files": files(paths),
                "count": paths.len(),
            }),
            UpdateNotice::Failed {
                base,
                reason,
                paths,
            } => serde_json::json!({
                "result": "failed",
                "base": short(base),
                "reason": reason,
                "files": files(paths),
                "count": paths.len(),
            }),
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn io_of(e: super::source::JsDirError) -> std::io::Error {
    match e {
        super::source::JsDirError::Incompatible => {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        }
        super::source::JsDirError::Io(m) => std::io::Error::other(m),
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| std::io::Error::other(format!("the task failed: {e}")))?
}

/// Opens the generation store of `root` and runs [`reconcile_with`], for a start that has already seeded the source
/// repository ([`install_base`]): the base is installed here without seeding it again.
pub async fn reconcile_on_start(
    root: &Path,
    evaluator: Arc<dyn Evaluate>,
    clock: Arc<dyn Clock>,
    disk: DiskSpace,
) -> std::io::Result<Option<StartReport>> {
    let at = root.to_path_buf();
    let store = blocking(move || GenerationStore::open(&at).map_err(io_of)).await?;
    let env = ReconcileEnv {
        root: root.to_path_buf(),
        store: Arc::new(store),
        evaluator,
        clock,
        disk,
    };
    reconcile_inner(&env, false).await
}

/// What the start has to do for the active generation.
enum Prep {
    /// No overlay, or one that fits the installed base.
    Nothing,
    Needed {
        id: u64,
        overlay: Overlay,
        meta: GenMeta,
        base: BaseTree,
    },
}

/// Reconciles the active generation with the installed base when they no longer match (the shipped commit differs, or
/// a file's base hash does), and writes the result. `Ok(Some(report))` is something to tell the user, a fresh one or one
/// a cut-off start left owed ([`StartReport::notice_needed`]); file it, then call [`clear_notice_record`]. `Err` leaves
/// the old generation active (the next start tries again).
/// The base is installed, and the source repository seeded from it, first ([`install_base`]).
pub async fn reconcile_with(env: &ReconcileEnv) -> std::io::Result<Option<StartReport>> {
    reconcile_inner(env, true).await
}

async fn reconcile_inner(env: &ReconcileEnv, seed: bool) -> std::io::Result<Option<StartReport>> {
    let (root, store) = (env.root.clone(), env.store.clone());
    let prep = blocking(move || {
        resume_deferred(&root, &store)?;
        let Some((id, overlay, meta)) = store.read_active()? else {
            return Ok(Prep::Nothing);
        };
        let base = if seed {
            install_base(&root)?
        } else {
            install_base_unseeded(&root)?
        };
        Ok(if fits(&meta, &overlay, &base.manifest) {
            Prep::Nothing
        } else {
            Prep::Needed {
                id,
                overlay,
                meta,
                base,
            }
        })
    })
    .await?;
    let Prep::Needed {
        id,
        overlay,
        meta,
        base,
    } = prep
    else {
        // What runs fits the base: no check is waiting any more.
        clear_deferred(&env.root);
        return Ok(read_notice_record(&env.root));
    };
    let mut rec = reconcile(env, &meta, &overlay, &base).await;
    // Asked once, so the outcome and the count of tries agree.
    let low = env.disk.low(&env.root);
    if let Outcome::Failed(why) = &rec.outcome {
        if low {
            rec.outcome = Outcome::Deferred(why.clone());
        }
    }
    let (root, store, now) = (env.root.clone(), env.store.clone(), env.clock.now_ms());
    blocking(move || persist(&root, &store, id, &meta, &base, rec, now, low, true))
        .await
        .map(Some)
}

/// The user's working copy: `<root>/vfs/files/repos/pidroid` ([`repo::WORKING_COPY`]).
fn working_copy(root: &Path) -> PathBuf {
    root.join("vfs").join("files").join("repos").join("pidroid")
}

/// Adds the replayed commits and their ref to the working copy, and returns the ref's name under
/// `refs/pidroid/rebased/`. Anything that goes wrong is logged: the working copy is the user's, and the replay does not
/// depend on it. Without a ref written or found, the name is the one a working copy seeded later would be told to use.
fn add_to_working_copy(root: &Path, replayed: &[String], repo_commit: &str) -> String {
    let default = repo::rebased_name(repo_commit);
    let ids: Option<Vec<ObjectId>> = replayed.iter().map(|h| parse_id(h)).collect();
    let (Some(ids), Some(tip)) = (ids, replayed.last().and_then(|h| parse_id(h))) else {
        return default;
    };
    let added = git::open_isolated(&repo::store_dir(root))
        .map_err(|e| std::io::Error::other(e.to_string()))
        .and_then(|store| repo::add_rebased(&working_copy(root), &store, &ids, tip, repo_commit));
    match added {
        Ok(RebasedReport::Written(name) | RebasedReport::Exists(name)) => name,
        Ok(RebasedReport::Taken) => {
            log::warn!(target: "pidroid::jsbuild", "the working copy's refs for the carried-over commits are taken by other commits");
            default
        }
        Ok(RebasedReport::NotARepo) => {
            log::info!(target: "pidroid::jsbuild", "no working copy to add the carried-over commits to");
            default
        }
        Err(e) => {
            log::warn!(target: "pidroid::jsbuild", "adding the carried-over commits to the working copy: {e}");
            default
        }
    }
}

/// Forgets the waiting check when it is generation `id`'s.
pub(super) fn clear_deferred_of(root: &Path, id: u64) {
    if read_deferred(root).is_some_and(|d| d.id == id) {
        clear_deferred(root);
    }
}

/// Writes what [`reconcile`] decided, in the order the module's text gives.
pub(super) fn persist(
    root: &Path,
    store: &GenerationStore,
    old_id: u64,
    old: &GenMeta,
    base: &BaseTree,
    rec: Reconciled,
    now_ms: u64,
    low: bool,
    // An update's own replay, which owes an Inbox item and settles the check that was waiting. A replay the user asked
    // for does neither: they see what came of it, and a waiting check goes only once their choice has started.
    for_update: bool,
) -> std::io::Result<StartReport> {
    let repo_commit = base.manifest.repo_commit.clone();
    let set_aside = |notice: UpdateNotice, why: String| -> std::io::Result<StartReport> {
        let report = StartReport {
            notice: Some(notice),
            generation: None,
        };
        write_notice_record(root, &report)?;
        store.park(old_id, &cut_chars(&why, 200))?;
        Ok(report)
    };
    if for_update && !matches!(rec.outcome, Outcome::Deferred(_)) {
        // The check came to an end. The generation is active until a step below changes that, so a cut checks again.
        clear_deferred(root);
    }
    let replayed = match rec.outcome {
        Outcome::Deferred(why) => {
            // The check could not run: nothing is set aside or reported, and an item a cut-off run owed is withdrawn.
            // The original code boots now, and the next start checks again. The record goes first, so a cut between the
            // steps loses nothing (the generation is still active).
            log::warn!(target: "pidroid::jsbuild", "checking generation {old_id} against the updated PiDroid did not run: {why}; the original code boots, and the next start checks again");
            clear_notice_record(root);
            let mut record = read_deferred(root)
                .filter(|d| d.id == old_id && d.base == repo_commit)
                .unwrap_or_else(|| Deferred {
                    id: old_id,
                    base: repo_commit.clone(),
                    ..Deferred::default()
                });
            // A check that did not run for want of room, on storage or in memory, is no try at it.
            let tried = !low && !rec.untried;
            if tried {
                record.count(now_ms);
            }
            if tried && record.attempts >= DEFERRED_TRIES {
                let report = set_aside(
                    UpdateNotice::Unchecked {
                        base: repo_commit,
                        paths: rec.edited,
                    },
                    "PiDroid could not check it against the updated version".into(),
                )?;
                clear_deferred(root);
                return Ok(report);
            }
            replace_atomic(
                &deferred_path(root),
                &serde_json::to_vec(&record).map_err(std::io::Error::other)?,
            )?;
            store.activate(None)?;
            return Ok(StartReport::default());
        }
        outcome @ (Outcome::Conflict { .. } | Outcome::Failed(_)) => {
            let why = failure_reason(&outcome).expect("a failed outcome");
            let notice = match outcome {
                Outcome::Conflict { commit, paths } => UpdateNotice::Conflict {
                    base: repo_commit,
                    commit,
                    generation: old_id,
                    subject: rec.subject,
                    paths,
                },
                Outcome::Failed(reason) => UpdateNotice::Failed {
                    base: repo_commit,
                    reason,
                    paths: rec.edited,
                },
                _ => unreachable!("matched above"),
            };
            return set_aside(notice, why);
        }
        Outcome::Applied => rec.replayed,
    };
    if replayed.is_empty() {
        // The new base has every change: nothing to run or tell.
        if for_update {
            clear_notice_record(root);
        }
        store.park(old_id, PART_OF_PIDROID)?;
        return Ok(StartReport::default());
    }
    // 2. The replayed commits for the user, and the item that is owed.
    let rebased = add_to_working_copy(root, &replayed, &repo_commit);
    let mut report = StartReport {
        notice: Some(UpdateNotice::Applied {
            base: repo_commit.clone(),
            rebased,
            tip: replayed.last().expect("checked above").clone(),
        }),
        generation: None,
    };
    if for_update {
        write_notice_record(root, &report)?;
    }
    let tip = replayed.last().expect("checked above").clone();
    if rec.overlay.files.is_empty() {
        // The carried-over commits change nothing in PiDroid's code: the base runs as it is.
        store.park(old_id, CARRIED_OUTSIDE_CODE)?;
        return Ok(report);
    }
    // 3. The candidate, as a new generation on the new base.
    let base_tree = base.load_tree_verified()?;
    let tree = rec
        .overlay
        .apply(&base_tree)
        .map_err(|e| std::io::Error::other(format!("the carried-over edits do not apply: {e}")))?;
    if let Some(candidate) = &rec.candidate {
        // The build that runs now is kept too: a switch that does not start goes back to it.
        let running = store
            .read_active()
            .ok()
            .flatten()
            .and_then(|(_, overlay, _)| overlay.apply(&base_tree).ok());
        cache_build(root, base, &base_tree, &tree, running.as_ref(), candidate);
    }
    let meta = GenMeta {
        base_commit: repo_commit,
        commit: tip,
        interface: base.manifest.interface_version,
        created_ms: now_ms,
        smoke: rec
            .candidate
            .as_ref()
            .map_or_else(SmokeResults::default, |c| {
                SmokeResults::from_steps(&c.smoke)
            }),
        snapshot_digest: hex(&rec.overlay.digest()),
        description: old.description.clone(),
        changes: rec.changes,
    };
    let id = store.install(&rec.overlay, meta)?;
    report.generation = Some(id);
    // 4. The old generation, last. A failure here only leaves a stale generation in Settings' list.
    if let Err(e) = store.park(old_id, &carried_into(id)) {
        log::warn!(target: "pidroid::jsbuild", "parking generation {old_id} after reconciling: {e}");
    }
    Ok(report)
}

/// Caches the passed candidate's build under the key of the tree it was built from, as an install does, so the start that
/// follows builds nothing. A cache that cannot be written costs a rebuild.
fn cache_build(
    root: &Path,
    base: &BaseTree,
    base_tree: &Tree,
    tree: &Tree,
    running: Option<&Tree>,
    candidate: &CandidateReport,
) {
    let (Some(bundle), Some(derived)) = (candidate.bundle(), candidate.derived.as_ref()) else {
        return;
    };
    let key_of = |t: &Tree| CacheKey {
        tree_hash: pidroid_bundle::tree_hash(t),
        rolldown: pidroid_bundle::ROLLDOWN_VERSION.to_string(),
        quickjs: base.manifest.quickjs.clone(),
        interface: crate::agent::INTERFACE_VERSION,
    };
    let key = key_of(tree);
    let put = BytecodeCache::open(&root.join("js").join("cache")).and_then(|cache| {
        cache.put(
            &key,
            &CachedBuild {
                entry: bundle.entry.clone(),
                chunks: bundle.chunks.clone(),
                derived: derived.clone(),
            },
        )?;
        let mut keep = vec![key.clone(), key_of(base_tree)];
        keep.extend(running.map(key_of));
        cache.evict(&keep);
        Ok(())
    });
    if let Err(e) = put {
        log::warn!(target: "pidroid::jsbuild", "caching the reconciled build: {e}");
    }
}

fn deferred_path(root: &Path) -> PathBuf {
    root.join("js").join("overlay").join(DEFERRED_FILE)
}

/// [`DEFERRED_FILE`]'s content.
#[derive(Default, Serialize, Deserialize)]
struct Deferred {
    id: u64,
    /// The tries counted: starts whose check did not run, [`DEFERRED_SPACING_MS`] apart.
    attempts: u32,
    /// When the last one was counted.
    #[serde(default)]
    counted_ms: u64,
    /// The first failed start seen with the clock earlier than [`Deferred::counted_ms`].
    #[serde(default)]
    back_ms: Option<u64>,
    /// The shipped commit they checked against: a later update starts the count again.
    #[serde(default)]
    base: String,
}

impl Deferred {
    /// Counts a failed start at `now_ms`, if it is far enough from the last counted one. While the clock reads earlier
    /// than that one, the spacing runs from the first start seen there, so a clock set back does not stall the count
    /// and one set right again does not hurry it.
    fn count(&mut self, now_ms: u64) {
        let since = if self.attempts == 0 {
            None
        } else if now_ms >= self.counted_ms {
            Some(self.counted_ms)
        } else {
            let back = self.back_ms.map_or(now_ms, |back| back.min(now_ms));
            self.back_ms = Some(back);
            Some(back)
        };
        if since.is_none_or(|since| now_ms - since >= DEFERRED_SPACING_MS) {
            self.attempts += 1;
            self.counted_ms = now_ms;
            self.back_ms = None;
        }
    }
}

/// The deferred check on disk, if any. 2.1.0 stored the generation's id alone, after one start.
fn read_deferred(root: &Path) -> Option<Deferred> {
    let text = std::fs::read_to_string(deferred_path(root)).ok()?;
    match text.trim().parse() {
        Ok(id) => Some(Deferred {
            id,
            attempts: 1,
            counted_ms: 0,
            back_ms: None,
            base: String::new(),
        }),
        Err(_) => serde_json::from_str(&text).ok(),
    }
}

/// The generation whose check against the updated PiDroid is still to be run, while the original code runs instead.
pub fn check_waiting(root: &Path) -> Option<u64> {
    read_deferred(root).map(|d| d.id)
}

/// Forgets a deferred check: the user chose what runs (Settings), so the next start must not undo it.
pub fn clear_deferred(root: &Path) {
    match std::fs::remove_file(deferred_path(root)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            log::warn!(target: "pidroid::jsbuild", "removing the deferred reconcile record: {e}")
        }
    }
}

/// A check that could not run at the last start is run again: its generation, when nothing else was chosen since, is made
/// the active one again. The record stays, with its count, until the check comes to an end. Anything else (another
/// generation active, the generation gone or parked) forgets the record.
fn resume_deferred(root: &Path, store: &GenerationStore) -> std::io::Result<()> {
    if !deferred_path(root).exists() {
        return Ok(());
    }
    let waiting = read_deferred(root).map(|d| d.id).filter(|id| {
        store.active_generation().is_none_or(|active| active == *id)
            && store
                .list()
                .iter()
                .any(|g| g.id == *id && g.parked.is_none())
    });
    match waiting {
        Some(id) if store.active_generation().is_none() => store.activate(Some(id))?,
        Some(_) => {}
        None => clear_deferred(root),
    }
    Ok(())
}

fn notice_path(root: &Path) -> PathBuf {
    root.join("js").join("overlay").join(NOTICE_FILE)
}

fn write_notice_record(root: &Path, report: &StartReport) -> std::io::Result<()> {
    replace_atomic(
        &notice_path(root),
        &serde_json::to_vec(report).map_err(std::io::Error::other)?,
    )
}

/// The Inbox item an earlier start owes (it was cut off before filing it), if any.
pub fn read_notice_record(root: &Path) -> Option<StartReport> {
    let bytes = std::fs::read(notice_path(root)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Removes the record once the item is filed.
pub fn clear_notice_record(root: &Path) {
    match std::fs::remove_file(notice_path(root)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            log::warn!(target: "pidroid::jsbuild", "removing the reconcile notice record: {e}")
        }
    }
}

/// Builds commits for the tests with the `git` binary.
#[cfg(test)]
pub(crate) mod test_git {
    use std::path::Path;
    use std::process::Command;

    /// Runs `git` in `dir` with no user or system configuration, fixed identities and dates, and `env`. No automatic
    /// maintenance: it runs in the background and would change `.git` while a test reads it.
    pub fn run(dir: &Path, args: &[&str], env: &[(&str, &Path)]) -> String {
        let mut cmd = Command::new("git");
        cmd.args(["-c", "maintenance.auto=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Ann")
            .env("GIT_AUTHOR_EMAIL", "ann@example.com")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "Ann")
            .env("GIT_COMMITTER_EMAIL", "ann@example.com")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    /// An empty repository at `dir` (a work tree with `.git`).
    pub fn init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        run(dir, &["init", "-q", "-b", "main", "."], &[]);
    }

    /// Writes the commit of exactly `files` (paths from the repository's root) with `parents` into the repository at
    /// `repo`, touching no ref, index or work-tree file. Its id.
    pub fn commit<'a>(
        repo: &Path,
        parents: &[&str],
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        message: &str,
    ) -> String {
        let scratch = tempfile::tempdir().unwrap();
        let work = scratch.path().join("w");
        std::fs::create_dir(&work).unwrap();
        for (path, bytes) in files {
            let at = work.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        let index = scratch.path().join("index");
        let git_dir = repo.join(".git");
        let env = [
            ("GIT_INDEX_FILE", index.as_path()),
            ("GIT_DIR", git_dir.as_path()),
            ("GIT_WORK_TREE", work.as_path()),
        ];
        run(&work, &["add", "-A", "."], &env);
        let tree = run(&work, &["write-tree"], &env);
        let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
        for p in parents {
            args.push("-p");
            args.push(*p);
        }
        run(&work, &args, &env)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::test_git;
    use super::*;
    use crate::broker::SystemClock;
    use crate::jsbuild::overlay::{hex_sha256, OverlayEntry};
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    /// Evaluates without building: the candidate passes unless `fail_if` says the tree's overlay fails.
    pub(crate) struct Fake {
        seen: Mutex<Vec<Vec<String>>>,
        /// The next evaluations are refused for want of memory.
        no_memory: std::sync::atomic::AtomicBool,
        /// The next evaluations fail for a reason that is not the code's (a fault hook: a converter timeout).
        transient: std::sync::atomic::AtomicBool,
        fail_if: Box<dyn Fn(&Overlay) -> bool + Send + Sync>,
    }

    impl Fake {
        pub(crate) fn passing() -> Arc<Self> {
            Self::failing_when(|_| false)
        }

        pub(crate) fn failing_when(
            f: impl Fn(&Overlay) -> bool + Send + Sync + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                transient: std::sync::atomic::AtomicBool::new(false),
                no_memory: Default::default(),
                fail_if: Box::new(f),
            })
        }

        pub(crate) fn transient(self: Arc<Self>, on: bool) -> Arc<Self> {
            self.transient
                .store(on, std::sync::atomic::Ordering::SeqCst);
            self
        }

        /// Checks are refused for want of memory.
        pub(crate) fn out_of_memory(self: Arc<Self>) -> Arc<Self> {
            self.no_memory
                .store(true, std::sync::atomic::Ordering::SeqCst);
            self
        }

        pub(crate) fn calls(&self) -> usize {
            self.seen.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl Evaluate for Fake {
        async fn evaluate(
            &self,
            staged: &StagedSource,
            store: &GenerationStore,
            base_commit: &str,
            _base: &Tree,
        ) -> CandidateReport {
            // What the real evaluation asks first: the proposal is of what is installed.
            assert!(staged.is_current(store, base_commit), "not current");
            let o = &staged.proposed.overlay;
            self.seen
                .lock()
                .unwrap()
                .push(o.files.keys().cloned().collect());
            if self.no_memory.load(std::sync::atomic::Ordering::SeqCst) {
                let mut failed = CandidateReport::for_test(staged, false, Vec::new());
                failed.build = Err("the JS build needs more memory than is free".into());
                failed.retryable = true;
                failed.memory_refused = true;
                failed
            } else if self.transient.load(std::sync::atomic::Ordering::SeqCst) {
                let step = crate::jsbuild::SmokeStep {
                    name: "boot".into(),
                    ok: false,
                    detail: "the sandbox for the smoke suite could not start".into(),
                };
                let mut failed = CandidateReport::for_test(staged, false, vec![step]);
                failed.build = Ok(());
                failed.retryable = true;
                failed
            } else if (self.fail_if)(o) {
                let step = crate::jsbuild::SmokeStep {
                    name: "turn".into(),
                    ok: false,
                    detail: "the turn did not finish".into(),
                };
                let mut failed = CandidateReport::for_test(staged, false, vec![step]);
                failed.build = Ok(());
                failed
            } else {
                CandidateReport::for_test_built(staged)
            }
        }
    }

    /// Installs `files` (`src/...`) as the base at `commit`, with the stamp `install_base` checks.
    pub(crate) fn write_base(
        root: &Path,
        commit: &str,
        interface: u32,
        files: &[(&str, &str)],
    ) -> BaseTree {
        let dir = root.join("js").join("base");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let mut m = BaseManifest {
            files: Default::default(),
            build_commit: commit.into(),
            repo_commit: commit.into(),
            interface_version: interface,
            rolldown: pidroid_bundle::ROLLDOWN_VERSION.into(),
            quickjs: "q".into(),
        };
        for (p, text) in files {
            let at = dir.join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
            m.files.insert(p.to_string(), hex_sha256(text.as_bytes()));
        }
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
        std::fs::write(
            dir.join(crate::resources::STAMP),
            super::super::source::BASE_SHA256,
        )
        .unwrap();
        BaseTree { dir, manifest: m }
    }

    fn gen_meta(base_commit: &str, commit: &str) -> GenMeta {
        GenMeta {
            base_commit: base_commit.into(),
            commit: commit.into(),
            interface: crate::agent::INTERFACE_VERSION,
            created_ms: 1,
            smoke: Default::default(),
            snapshot_digest: "d".into(),
            description: "make it blue".into(),
            changes: Vec::new(),
        }
    }

    /// A file of the repository: `src/...` paths are `runtime-js/src/...`, others are from the root.
    fn repo_path(p: &str) -> String {
        if p.starts_with("src/") {
            format!("runtime-js/{p}")
        } else {
            p.to_string()
        }
    }

    type Files = BTreeMap<String, Vec<u8>>;

    fn files_of(src: &[(&str, &str)]) -> Files {
        let mut f: Files = src
            .iter()
            .map(|(p, t)| (repo_path(p), t.as_bytes().to_vec()))
            .collect();
        f.insert("README.md".into(), b"readme\n".to_vec());
        f
    }

    fn commit_files(store: &Path, parents: &[&str], files: &Files, message: &str) -> String {
        test_git::commit(
            store,
            parents,
            files.iter().map(|(p, b)| (p.as_str(), b.as_slice())),
            message,
        )
    }

    /// One user commit: its message and its edits (`None` deletes).
    type UserCommit<'a> = (&'a str, &'a [(&'a str, Option<&'a str>)]);

    /// A data directory after an APK update: the store holds the old shipped commit (`old_files`), the user's
    /// `commits` on it and the new shipped commit (`new_files`, installed as the base at `new_interface`); the active
    /// generation was installed from the last commit.
    pub(crate) struct Fixture {
        pub(crate) dir: tempfile::TempDir,
        pub(crate) old_id: u64,
        old_base: String,
        /// The user's commits, oldest first.
        pub(crate) commits: Vec<String>,
        pub(crate) new_base: BaseTree,
    }

    impl Fixture {
        fn store(&self) -> gix::Repository {
            git::open_isolated(&repo::store_dir(self.dir.path())).unwrap()
        }

        fn new_commit(&self) -> String {
            self.new_base.manifest.repo_commit.clone()
        }
    }

    pub(crate) fn fixture(
        old_files: &[(&str, &str)],
        commits: &[UserCommit],
        new_files: &[(&str, &str)],
        new_interface: u32,
    ) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        // The JS data directory first (it refuses a `js/` it did not make), then the store in it.
        let store = GenerationStore::open(dir.path()).unwrap();
        let store_path = repo::store_dir(dir.path());
        test_git::init(&store_path);
        let old = files_of(old_files);
        let old_base = commit_files(&store_path, &[], &old, "PiDroid 1");
        let mut files = old.clone();
        let mut ids: Vec<String> = Vec::new();
        for (message, edits) in commits {
            for (p, text) in *edits {
                match text {
                    Some(t) => files.insert(repo_path(p), t.as_bytes().to_vec()),
                    None => files.remove(&repo_path(p)),
                };
            }
            let parent = ids.last().cloned().unwrap_or_else(|| old_base.clone());
            ids.push(commit_files(&store_path, &[&parent], &files, message));
        }
        let new_commit = commit_files(&store_path, &[], &files_of(new_files), "PiDroid 2");
        // The generation's overlay: its src against the old shipped commit.
        let mut overlay = Overlay::default();
        for (path, bytes) in &files {
            let Some(src) = path.strip_prefix("runtime-js/") else {
                continue;
            };
            match old.get(path) {
                Some(b) if b == bytes => {}
                Some(b) => {
                    overlay.files.insert(
                        src.to_string(),
                        OverlayEntry::Edited {
                            bytes: bytes.clone(),
                            base_hash: hex_sha256(b),
                        },
                    );
                }
                None => {
                    overlay.files.insert(
                        src.to_string(),
                        OverlayEntry::New {
                            bytes: bytes.clone(),
                        },
                    );
                }
            }
        }
        for (path, b) in &old {
            if let (Some(src), false) = (path.strip_prefix("runtime-js/"), files.contains_key(path))
            {
                overlay.files.insert(
                    src.to_string(),
                    OverlayEntry::Deleted {
                        base_hash: hex_sha256(b),
                    },
                );
            }
        }
        let tip = ids.last().cloned().unwrap_or_else(|| old_base.clone());
        let old_id = store.install(&overlay, gen_meta(&old_base, &tip)).unwrap();
        let new_base = write_base(dir.path(), &new_commit, new_interface, new_files);
        Fixture {
            dir,
            old_id,
            old_base,
            commits: ids,
            new_base,
        }
    }

    fn env_for(f: &Fixture, ev: Arc<Fake>) -> ReconcileEnv {
        ReconcileEnv {
            root: f.dir.path().to_path_buf(),
            store: Arc::new(GenerationStore::open(f.dir.path()).unwrap()),
            evaluator: ev,
            clock: Arc::new(SystemClock),
            disk: Default::default(),
        }
    }

    async fn run(f: &Fixture, ev: &Arc<Fake>) -> Reconciled {
        let env = env_for(f, ev.clone());
        let (id, overlay, meta) = env.store.read_active().unwrap().unwrap();
        assert_eq!(id, f.old_id);
        reconcile(&env, &meta, &overlay, &f.new_base).await
    }

    /// A check that fails while storage is low may have failed for want of room: nothing is set aside, and the same
    /// failure with room is.
    #[tokio::test]
    async fn a_failed_check_on_low_storage_does_not_set_the_edit_aside() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        let mut env = env_for(&f, Fake::failing_when(|_| true));
        env.disk = DiskSpace::new(|_| Ok(0));
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert_eq!(report.generation, None);
        assert_eq!(report.notice, None);
        assert_eq!(env.store.list()[0].parked, None);
        env.disk = DiskSpace::new(|_| Ok(u64::MAX));
        reconcile_with(&env).await.unwrap();
        assert!(env.store.list()[0].parked.is_some());
    }

    /// Starts whose check does not run on low storage never count, however far apart; with room the count goes on.
    #[tokio::test]
    async fn low_storage_starts_never_give_the_check_up() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        reconcile_with(&env_at(&f, DEFERRED_SPACING_MS))
            .await
            .unwrap();
        for start in 2..3 * u64::from(DEFERRED_TRIES) {
            let mut env = env_at(&f, start * DEFERRED_SPACING_MS);
            env.disk = DiskSpace::new(|_| Ok(0));
            reconcile_with(&env).await.unwrap();
            assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 1);
            assert_eq!(env.store.list()[0].parked, None);
            assert_eq!(env.store.active_generation(), None);
        }
        reconcile_with(&env_at(&f, 100 * DEFERRED_SPACING_MS))
            .await
            .unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 2);
    }

    /// A build refused for memory was never tried: it does not count towards giving the check up.
    #[tokio::test]
    async fn starts_refused_for_memory_never_give_the_check_up() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        for start in 1..3 * u64::from(DEFERRED_TRIES) {
            let mut env = env_at(&f, start * DEFERRED_SPACING_MS);
            env.evaluator = Fake::passing().out_of_memory();
            reconcile_with(&env).await.unwrap();
            assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 0);
            assert_eq!(env.store.list()[0].parked, None);
            assert_eq!(env.store.active_generation(), None);
        }
        assert_eq!(check_waiting(f.dir.path()), Some(f.old_id));
    }

    /// The generation is deactivated only once the record that brings it back is written.
    #[test]
    fn a_notice_record_without_a_tip_still_reads() {
        let read: UpdateNotice =
            serde_json::from_str(r#"{"result":"applied","base":"b","rebased":"r"}"#).unwrap();
        assert!(matches!(read, UpdateNotice::Applied { tip, .. } if tip.is_empty()));
    }

    #[tokio::test]
    async fn a_record_that_cannot_be_written_leaves_the_generation_active() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        // A directory where the record goes: writing it fails.
        std::fs::create_dir_all(deferred_path(f.dir.path()).join("in the way")).unwrap();
        for low in [0, u64::MAX] {
            let mut env = env_at(&f, DEFERRED_SPACING_MS);
            env.disk = DiskSpace::new(move |_| Ok(low));
            reconcile_with(&env).await.unwrap_err();
            assert_eq!(env.store.active_generation(), Some(f.old_id));
            assert_eq!(env.store.list()[0].parked, None);
        }
    }

    fn parents(store: &gix::Repository, id: &str) -> Vec<String> {
        let c = git::read_commit(store, ObjectId::from_hex(id.as_bytes()).unwrap()).unwrap();
        c.parents.iter().map(ObjectId::to_string).collect()
    }

    fn src_file(store: &gix::Repository, id: &str, path: &str) -> String {
        let files =
            git::files_under(store, ObjectId::from_hex(id.as_bytes()).unwrap(), "").unwrap();
        match &files[path] {
            git::Entry::File { bytes } => String::from_utf8(bytes.clone()).unwrap(),
            e => panic!("{e:?}"),
        }
    }

    pub(crate) const A0: &str = "a v0\n";
    pub(crate) const A1: &str = "a v1\n";
    pub(crate) const A_EDIT: &str = "a mine\n";
    const B0: &str = "b v0\n";
    const IV: u32 = crate::agent::INTERFACE_VERSION;

    #[tokio::test]
    async fn a_clean_replay_is_checked_and_installed() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[
                ("edit a", &[("src/a.ts", Some(A_EDIT))]),
                ("add n", &[("src/n.ts", Some("n\n"))]),
            ],
            &[("src/a.ts", A0), ("src/b.ts", "b v1\n")],
            IV,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert_eq!(r.outcome, Outcome::Applied);
        assert_eq!(r.replayed.len(), 2);
        assert_eq!(
            r.overlay.files.keys().collect::<Vec<_>>(),
            ["src/a.ts", "src/n.ts"]
        );
        assert_eq!(ev.calls(), 1, "the candidate is evaluated once");
        let store = f.store();
        assert_eq!(parents(&store, &r.replayed[0]), [f.new_commit()]);
        assert_eq!(parents(&store, &r.replayed[1]), [r.replayed[0].clone()]);
        // The new base's change and the user's, together.
        assert_eq!(
            src_file(&store, &r.replayed[1], "runtime-js/src/b.ts"),
            "b v1\n"
        );
        assert_eq!(
            src_file(&store, &r.replayed[1], "runtime-js/src/a.ts"),
            A_EDIT
        );
        let c = git::read_commit(
            &store,
            ObjectId::from_hex(r.replayed[0].as_bytes()).unwrap(),
        )
        .unwrap();
        assert_eq!(c.author.name, "Ann");
        assert_eq!(c.message, "edit a\n");
        assert_eq!(c.committer.email, "build@pidroid.invalid");

        // Persisting it: a new generation on the new base, from the last replayed commit; the old one parked.
        let env = env_for(&f, Fake::passing());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        let id = report.generation.unwrap();
        let (active, overlay, meta) = env.store.read_active().unwrap().unwrap();
        assert_eq!(active, id);
        assert_eq!(meta.base_commit, f.new_commit());
        assert_eq!(
            &meta.commit,
            r.replayed.last().unwrap(),
            "the same commits again"
        );
        assert_eq!(meta.description, "make it blue");
        assert_eq!(overlay, r.overlay);
        overlay.validate(&f.new_base.manifest).unwrap();
        assert!(env
            .store
            .list()
            .iter()
            .any(|g| g.id == f.old_id && g.parked.is_some()));
        // One item, owed until it is filed.
        let owed = StartReport {
            notice: Some(UpdateNotice::Applied {
                base: f.new_commit(),
                rebased: f.new_commit()[..12].to_string(),
                tip: env.store.read_active().unwrap().unwrap().2.commit,
            }),
            generation: None,
        };
        assert_eq!(read_notice_record(f.dir.path()), Some(owed.clone()));
        assert_eq!(
            report.notice_detail().unwrap(),
            serde_json::json!({
                "result": "applied",
                "base": &f.new_commit()[..12],
                "rebased": &f.new_commit()[..12],
                "tip": env.store.read_active().unwrap().unwrap().2.commit,
            })
        );
        assert_eq!(reconcile_with(&env).await.unwrap(), Some(owed));
        clear_notice_record(f.dir.path());
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
    }

    #[tokio::test]
    async fn an_upstreamed_commit_is_dropped() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[
                ("same as upstream", &[("src/a.ts", Some(A1))]),
                ("edit b", &[("src/b.ts", Some("b mine\n"))]),
            ],
            &[("src/a.ts", A1), ("src/b.ts", B0)],
            IV,
        );
        let r = run(&f, &Fake::passing()).await;
        assert_eq!(r.outcome, Outcome::Applied);
        assert_eq!(r.replayed.len(), 1, "the first commit became empty");
        assert_eq!(parents(&f.store(), &r.replayed[0]), [f.new_commit()]);
        assert_eq!(r.overlay.files.keys().collect::<Vec<_>>(), ["src/b.ts"]);
    }

    #[tokio::test]
    async fn everything_upstreamed_leaves_nothing_to_run_or_tell() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("same as upstream", &[("src/a.ts", Some(A1))])],
            &[("src/a.ts", A1)],
            IV,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert_eq!(r.outcome, Outcome::Applied);
        assert!(r.replayed.is_empty() && r.overlay.files.is_empty());
        assert_eq!(ev.calls(), 0);
        // A record an earlier, cut-off run left is withdrawn.
        write_notice_record(
            f.dir.path(),
            &StartReport {
                notice: Some(UpdateNotice::Applied {
                    base: "x".into(),
                    rebased: "x".into(),
                    tip: String::new(),
                }),
                generation: None,
            },
        )
        .unwrap();
        let env = env_for(&f, ev);
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(!report.notice_needed());
        assert_eq!(env.store.active_generation(), None);
        assert!(read_notice_record(f.dir.path()).is_none());
        assert!(env.store.list()[0].parked.is_some());
        assert_eq!(
            reconcile_with(&env).await.unwrap(),
            None,
            "no spurious item"
        );
    }

    #[tokio::test]
    async fn an_overlapping_change_is_a_conflict_and_the_base_boots() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[
                ("edit b", &[("src/b.ts", Some("b mine\n"))]),
                (
                    "Make it blue\n\nLonger text.",
                    &[("src/a.ts", Some(A_EDIT))],
                ),
            ],
            &[("src/a.ts", A1), ("src/b.ts", B0)],
            IV,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert_eq!(
            r.outcome,
            Outcome::Conflict {
                commit: f.commits[1].clone(),
                paths: vec!["runtime-js/src/a.ts".into()],
            }
        );
        assert_eq!(r.subject, "Make it blue");
        assert_eq!(ev.calls(), 0);
        let env = env_for(&f, ev);
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert_eq!(env.store.active_generation(), None, "the base boots");
        assert!(report.generation.is_none());
        let detail = report.notice_detail().unwrap();
        assert_eq!(detail["result"], "conflict");
        assert_eq!(detail["subject"], "Make it blue");
        assert_eq!(detail["files"], serde_json::json!(["runtime-js/src/a.ts"]));
        assert_eq!(detail["count"], 1);
        let parked = env.store.list()[0].parked.clone().unwrap();
        assert!(parked.contains("clash"), "{parked}");
        // A restart before the item is filed gets the same item.
        assert_eq!(reconcile_with(&env).await.unwrap(), Some(report));
    }

    #[tokio::test]
    async fn a_merge_commit_in_the_chain_is_a_conflict() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            IV,
        );
        // A side branch from the old base, merged.
        let store_path = repo::store_dir(f.dir.path());
        let mut side = files_of(&[("src/a.ts", A0), ("src/b.ts", "b side\n")]);
        let side_id = commit_files(&store_path, &[&f.old_base], &side, "side");
        side.insert("runtime-js/src/a.ts".into(), A_EDIT.as_bytes().to_vec());
        let merge = commit_files(&store_path, &[&f.commits[0], &side_id], &side, "Merge side");
        let env = env_for(&f, Fake::passing());
        let (_, overlay, _) = env.store.read_active().unwrap().unwrap();
        let r = reconcile(&env, &gen_meta(&f.old_base, &merge), &overlay, &f.new_base).await;
        assert_eq!(
            r.outcome,
            Outcome::Conflict {
                commit: merge,
                paths: vec!["runtime-js/src/b.ts".into()],
            }
        );
        assert_eq!(r.subject, "Merge side");
    }

    /// A commit with `tree` and the one `parent`, written with gix (git's own tools do not write a tree whose
    /// entries repeat one subtree without reading it all).
    fn raw_commit(
        store: &gix::Repository,
        tree: ObjectId,
        parent: ObjectId,
        message: &str,
    ) -> ObjectId {
        let sig = gix::actor::Signature {
            name: "Ann".into(),
            email: "ann@example.com".into(),
            time: gix::date::Time::new(1_767_225_600, 0),
        };
        let commit = gix::objs::Commit {
            tree,
            parents: [parent].into_iter().collect(),
            author: sig.clone(),
            committer: sig,
            encoding: None,
            message: message.into(),
            extra_headers: Vec::new(),
        };
        store.write_object(&commit).unwrap().detach()
    }

    /// A tree of 1,000 entries that all name `id` (of `kind`).
    fn fan(store: &gix::Repository, kind: gix::objs::tree::EntryKind, id: ObjectId) -> ObjectId {
        let mut entries: Vec<gix::objs::tree::Entry> = (0..1000)
            .map(|i| gix::objs::tree::Entry {
                mode: kind.into(),
                filename: format!("e{i}").into(),
                oid: id,
            })
            .collect();
        entries.sort();
        store
            .write_object(gix::objs::Tree { entries })
            .unwrap()
            .detach()
    }

    #[tokio::test]
    async fn a_commit_too_large_to_walk_fails_the_replay_without_merging_it() {
        use gix::objs::tree::EntryKind;
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            IV,
        );
        let store = f.store();
        let edit = ObjectId::from_hex(f.commits[0].as_bytes()).unwrap();
        let edit_tree = git::read_commit(&store, edit).unwrap().tree;
        // The first commit adds 1,000 x 1,000 x 1,000 files in a few hundred KB of trees; the second removes them, so
        // the tip is ordinary.
        let blob = store.write_blob(b"x\n").unwrap().detach();
        let top = fan(
            &store,
            EntryKind::Tree,
            fan(&store, EntryKind::Tree, fan(&store, EntryKind::Blob, blob)),
        );
        let mut editor = store.edit_tree(edit_tree).unwrap();
        editor.upsert("x", EntryKind::Tree, top).unwrap();
        let huge_tree = editor.write().unwrap().detach();
        let add = raw_commit(&store, huge_tree, edit, "add a huge tree\n");
        let remove = raw_commit(&store, edit_tree, add, "remove it\n");

        let env = env_for(&f, Fake::passing());
        let (_, overlay, _) = env.store.read_active().unwrap().unwrap();
        let meta = gen_meta(&f.old_base, &remove.to_string());
        let started = std::time::Instant::now();
        let r = reconcile(&env, &meta, &overlay, &f.new_base).await;
        assert!(
            matches!(&r.outcome, Outcome::Failed(w) if w.contains("too large to carry over")),
            "{:?}",
            r.outcome
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[tokio::test]
    async fn an_interface_change_replays_and_checks_the_edits() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0), ("src/b.ts", "b v1\n")],
            IV + 1,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert_eq!(r.outcome, Outcome::Applied);
        assert_eq!(r.replayed.len(), 1);
        assert_eq!(ev.calls(), 1, "the candidate is evaluated");
    }

    #[tokio::test]
    async fn an_edit_from_a_newer_interface_is_set_aside_without_a_replay() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV - 1,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert!(
            matches!(&r.outcome, Outcome::Failed(why) if why.contains("newer version")),
            "{:?}",
            r.outcome
        );
        assert_eq!(ev.calls(), 0);
    }

    #[test]
    fn replaced_reasons_read_back() {
        assert_eq!(
            replaced_by(&carried_into(7)),
            Some(Replaced::CarriedInto(7))
        );
        // The wording earlier releases wrote.
        assert_eq!(
            replaced_by(
                "it was made for the earlier PiDroid; generation 5 carries its changes forward"
            ),
            Some(Replaced::CarriedInto(5))
        );
        assert_eq!(replaced_by(PART_OF_PIDROID), Some(Replaced::PartOfPiDroid));
        assert_eq!(
            replaced_by(CARRIED_OUTSIDE_CODE),
            Some(Replaced::CarriedOutsideCode)
        );
        for failed in [
            "it did not start: boom",
            "it kept PiDroid from starting (2 starts in a row did not finish)",
            "it did not work with the updated PiDroid: x",
            "its changes clash with changes made in the new PiDroid",
        ] {
            assert_eq!(replaced_by(failed), None, "{failed}");
        }
    }

    #[test]
    fn a_conflict_is_said_in_plain_words() {
        let conflict = Outcome::Conflict {
            commit: "0".repeat(40),
            paths: vec!["src/a.ts".into()],
        };
        assert_eq!(
            failure_reason(&conflict).as_deref(),
            Some("its changes clash with changes made in the new PiDroid")
        );
    }

    #[test]
    fn a_replayed_edit_calling_a_retired_host_function_is_refused() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[(
                "call it",
                &[("src/a.ts", Some("hostCall(\"gone_fn\", {});\n"))],
            )],
            &[("src/a.ts", A0)],
            IV + 1,
        );
        let env = env_for(&f, Fake::passing());
        let (_, _, meta) = env.store.read_active().unwrap().unwrap();
        let store = repo::store_dir(f.dir.path());
        let r = replay(&store, &meta, &f.new_base.manifest, &["gone_fn"]);
        assert!(
            matches!(&r, Replay::Failed(why) if why.contains("src/a.ts") && why.contains("gone_fn"))
        );
        let r = replay(&store, &meta, &f.new_base.manifest, &["other_fn"]);
        assert!(matches!(r, Replay::Commits { .. }));
    }

    #[tokio::test]
    async fn a_candidate_that_fails_its_check_boots_the_base() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[
                ("edit a", &[("src/a.ts", Some(A_EDIT))]),
                ("edit b", &[("src/b.ts", Some("b mine\n"))]),
            ],
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            IV,
        );
        // Each change is fine on its own; the two together fail the smoke suite.
        let ev = Fake::failing_when(|o| {
            o.files.contains_key("src/a.ts") && o.files.contains_key("src/b.ts")
        });
        let r = run(&f, &ev).await;
        assert!(
            matches!(&r.outcome, Outcome::Failed(w) if w.contains("smoke step turn")),
            "{:?}",
            r.outcome
        );
        let env = env_for(&f, ev.clone());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert_eq!(env.store.active_generation(), None);
        assert!(env.store.list()[0].parked.is_some());
        let detail = report.notice_detail().unwrap();
        assert_eq!(detail["result"], "failed");
        assert_eq!(
            detail["files"],
            serde_json::json!(["runtime-js/src/a.ts", "runtime-js/src/b.ts"])
        );
        assert!(detail["reason"]
            .as_str()
            .unwrap()
            .contains("smoke step turn"));
    }

    #[tokio::test]
    async fn a_generation_without_a_commit_fails_clearly() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        let env = env_for(&f, Fake::passing());
        let (_, overlay, _) = env.store.read_active().unwrap().unwrap();
        let r = reconcile(&env, &gen_meta(&f.old_base, ""), &overlay, &f.new_base).await;
        assert!(
            matches!(&r.outcome, Outcome::Failed(w) if w.contains("no record of the commit")),
            "{:?}",
            r.outcome
        );
        assert_eq!(r.edited, ["runtime-js/src/a.ts"]);
    }

    #[tokio::test]
    async fn a_change_outside_src_alone_is_carried_over_and_the_base_runs() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("docs", &[("README.md", Some("mine\n"))])],
            &[("src/a.ts", A1)],
            IV,
        );
        let ev = Fake::passing();
        let env = env_for(&f, ev.clone());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert_eq!(ev.calls(), 0, "nothing of PiDroid's code to check");
        assert!(report.generation.is_none());
        assert_eq!(env.store.active_generation(), None);
        assert!(env.store.list()[0].parked.is_some());
        assert!(matches!(report.notice, Some(UpdateNotice::Applied { .. })));
    }

    fn change(commit: Option<&str>, approved: &str) -> Change {
        Change {
            commit: commit.map(Into::into),
            approved: approved.into(),
        }
    }

    /// Starts the app on the updated base and returns the carried version's commit and record.
    async fn carried(f: &Fixture) -> (String, Vec<Change>) {
        let env = env_for(f, Fake::passing());
        reconcile_with(&env).await.unwrap().unwrap();
        clear_notice_record(f.dir.path());
        let (_, _, meta) = env.store.read_active().unwrap().unwrap();
        (meta.commit, meta.changes)
    }

    /// A version with no record of what was approved takes each commit it was carried from as that.
    #[tokio::test]
    async fn an_update_records_the_commit_each_change_was_carried_from() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[
                ("edit a", &[("src/a.ts", Some(A_EDIT))]),
                ("add n", &[("src/n.ts", Some("n\n"))]),
            ],
            &[("src/a.ts", A0), ("src/b.ts", "b\n")],
            IV,
        );
        let (tip, changes) = carried(&f).await;
        let store = f.store();
        let first = parents(&store, &tip).remove(0);
        assert_eq!(
            changes,
            [
                change(Some(&first), &f.commits[0]),
                change(Some(&tip), &f.commits[1]),
            ]
        );
    }

    /// A change the new base has stays in the record, without a commit, and later updates keep it and the commits the
    /// user approved.
    #[tokio::test]
    async fn a_dropped_change_is_kept_and_a_second_update_keeps_what_was_approved() {
        let mut f = fixture(
            &[("src/a.ts", A0)],
            &[
                ("edit a", &[("src/a.ts", Some(A_EDIT))]),
                ("add n", &[("src/n.ts", Some("n\n"))]),
            ],
            &[("src/a.ts", A_EDIT)],
            IV,
        );
        let (tip, changes) = carried(&f).await;
        assert_eq!(
            changes,
            [
                change(None, &f.commits[0]),
                change(Some(&tip), &f.commits[1]),
            ]
        );

        let files = [("src/a.ts", A_EDIT), ("src/b.ts", "b\n")];
        let third = commit_files(
            &repo::store_dir(f.dir.path()),
            &[],
            &files_of(&files),
            "PiDroid 3",
        );
        f.new_base = write_base(f.dir.path(), &third, IV, &files);
        let (again, changes) = carried(&f).await;
        assert_ne!(again, tip);
        assert_eq!(
            changes,
            [
                change(None, &f.commits[0]),
                change(Some(&again), &f.commits[1]),
            ]
        );
    }

    #[tokio::test]
    async fn reconcile_is_idempotent_if_interrupted() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[("edit b", &[("src/b.ts", Some("b mine\n"))])],
            &[("src/a.ts", A1), ("src/b.ts", B0)],
            IV,
        );
        let expected = run(&f, &Fake::passing()).await.replayed;
        // A crash after the new generation is written and before `active` is flipped.
        let env = env_for(&f, Fake::passing());
        env.store.fail_next_install_before_flip();
        assert!(reconcile_with(&env).await.is_err());
        assert_eq!(
            env.store.active_generation(),
            Some(f.old_id),
            "still the old one"
        );
        drop(env);
        // The next start (a fresh store sweeps the unflipped directory) does it all again, with the same commits.
        let env = env_for(&f, Fake::passing());
        let ids: Vec<u64> = env.store.list().iter().map(|g| g.id).collect();
        assert_eq!(ids, [f.old_id], "no half-written generation is left");
        let report = reconcile_with(&env).await.unwrap().unwrap();
        let id = report.generation.unwrap();
        assert_eq!(env.store.active_generation(), Some(id));
        let (_, _, meta) = env.store.read_active().unwrap().unwrap();
        assert_eq!(&meta.commit, expected.last().unwrap());
        let listed = env.store.list();
        assert_eq!(listed.len(), 2);
        assert!(listed
            .iter()
            .find(|g| g.id == f.old_id)
            .unwrap()
            .parked
            .is_some());
        // And a cut after the flip finds nothing left to do but the item.
        let owed = StartReport {
            generation: None,
            ..report
        };
        assert_eq!(reconcile_with(&env).await.unwrap(), Some(owed));
    }

    #[tokio::test]
    async fn a_check_that_could_not_run_sets_nothing_aside_and_the_next_start_retries() {
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            IV,
        );
        // An item a cut-off run owed is withdrawn too: what happens is not known yet.
        write_notice_record(
            f.dir.path(),
            &StartReport {
                notice: Some(UpdateNotice::Applied {
                    base: "x".into(),
                    rebased: "x".into(),
                    tip: String::new(),
                }),
                generation: None,
            },
        )
        .unwrap();
        // The converter times out: nothing is set aside, no item is filed, the original code boots.
        let env = env_for(&f, Fake::passing().transient(true));
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(!report.notice_needed() && report.generation.is_none());
        assert_eq!(
            env.store.active_generation(),
            None,
            "the original code boots"
        );
        let listed = env.store.list();
        assert_eq!(listed.len(), 1);
        assert!(
            listed[0].parked.is_none(),
            "the generation is not set aside"
        );
        assert!(read_notice_record(f.dir.path()).is_none());
        drop(env);
        // The next start, with the converter answering: the commits are replayed and installed.
        let env = env_for(&f, Fake::passing());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        let id = report.generation.expect("a new generation");
        assert_eq!(env.store.active_generation(), Some(id));
        let (_, _, meta) = env.store.read_active().unwrap().unwrap();
        assert_eq!(meta.base_commit, f.new_commit());
        assert!(!deferred_path(f.dir.path()).exists());
        let old = env
            .store
            .list()
            .into_iter()
            .find(|g| g.id == f.old_id)
            .unwrap();
        assert!(old.parked.is_some(), "replaced by the new one");
    }

    #[tokio::test]
    async fn a_store_that_cannot_be_read_from_disk_defers() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        std::fs::remove_dir_all(repo::store_dir(f.dir.path())).unwrap();
        let r = run(&f, &Fake::passing()).await;
        assert!(matches!(r.outcome, Outcome::Deferred(_)), "{:?}", r.outcome);
    }

    #[tokio::test]
    async fn a_store_without_the_new_shipped_commit_defers_and_sets_nothing_aside() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        // This start's seeding did not add the new pack (a full disk): the store lacks the new shipped commit.
        let hex = f.new_commit();
        std::fs::remove_file(
            repo::store_dir(f.dir.path())
                .join(".git/objects")
                .join(&hex[..2])
                .join(&hex[2..]),
        )
        .unwrap();
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert!(
            matches!(&r.outcome, Outcome::Deferred(w) if w.contains("not ready")),
            "{:?}",
            r.outcome
        );
        let env = env_for(&f, ev.clone());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(!report.notice_needed());
        assert_eq!(env.store.active_generation(), None, "the base boots now");
        assert!(env.store.list()[0].parked.is_none(), "nothing is set aside");
        assert!(
            deferred_path(f.dir.path()).exists(),
            "the next start checks again"
        );
        assert_eq!(ev.calls(), 0);
    }

    #[tokio::test]
    async fn a_rebased_ref_at_other_commits_is_kept_and_the_item_names_the_new_one() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        // A working copy that has the new shipped commit and, under this update's ref name, other commits (an earlier
        // replay of a generation the user has since rolled back from).
        let work = working_copy(f.dir.path());
        test_git::init(&work);
        let store = repo::store_dir(f.dir.path());
        for id in [f.new_commit(), f.old_base.clone()] {
            test_git::run(&work, &["fetch", "-q", &store.to_string_lossy(), &id], &[]);
        }
        let first = format!("refs/pidroid/rebased/{}", &f.new_commit()[..12]);
        test_git::run(&work, &["update-ref", &first, &f.old_base], &[]);
        let env = env_for(&f, Fake::passing());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        let (_, _, meta) = env.store.read_active().unwrap().unwrap();
        let name = format!("{}-{}", &f.new_commit()[..12], &meta.commit[..12]);
        assert_eq!(
            report.notice,
            Some(UpdateNotice::Applied {
                base: f.new_commit(),
                rebased: name.clone(),
                tip: meta.commit.clone(),
            })
        );
        assert_eq!(report.notice_detail().unwrap()["rebased"], name.as_str());
        assert_eq!(
            test_git::run(
                &work,
                &["rev-parse", &format!("refs/pidroid/rebased/{name}")],
                &[]
            ),
            meta.commit,
            "the item and the ref agree"
        );
        assert_eq!(
            test_git::run(&work, &["rev-parse", &first], &[]),
            f.old_base,
            "the earlier ref is not overwritten"
        );
    }

    #[tokio::test]
    async fn a_check_that_never_runs_is_given_up_after_three_tries() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        for start in 1..DEFERRED_TRIES {
            let env = env_at(&f, u64::from(start) * DEFERRED_SPACING_MS);
            let report = reconcile_with(&env).await.unwrap().unwrap();
            assert!(!report.notice_needed(), "start {start} says nothing");
            assert!(env.store.list()[0].parked.is_none(), "start {start}");
            assert!(check_waiting(f.dir.path()).is_some(), "start {start}");
        }
        let env = env_at(&f, u64::from(DEFERRED_TRIES) * DEFERRED_SPACING_MS);
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(matches!(
            report.notice,
            Some(UpdateNotice::Unchecked { .. })
        ));
        assert_eq!(report.notice_detail().unwrap()["result"], "unchecked");
        assert_eq!(env.store.active_generation(), None);
        assert!(env.store.list()[0].parked.is_some(), "set aside, and kept");
        assert!(check_waiting(f.dir.path()).is_none());
        clear_notice_record(f.dir.path());
        let ev = Fake::passing();
        let env = env_for(&f, ev.clone());
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
        assert_eq!(ev.calls(), 0, "nothing is built again");
    }

    #[tokio::test]
    async fn a_record_from_the_release_before_resumes_and_the_new_update_counts_afresh() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        let env = env_for(&f, Fake::passing());
        env.store.activate(None).unwrap();
        std::fs::write(deferred_path(f.dir.path()), f.old_id.to_string()).unwrap();
        assert_eq!(check_waiting(f.dir.path()), Some(f.old_id));
        let env = env_for(&f, Fake::passing().transient(true));
        reconcile_with(&env).await.unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 1);
    }

    #[tokio::test]
    async fn a_later_update_starts_the_count_again() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        let env = env_for(&f, Fake::passing().transient(true));
        reconcile_with(&env).await.unwrap();
        let mut record = read_deferred(f.dir.path()).unwrap();
        (record.attempts, record.base) = (DEFERRED_TRIES - 1, "an earlier update".into());
        std::fs::write(
            deferred_path(f.dir.path()),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        let env = env_for(&f, Fake::passing().transient(true));
        reconcile_with(&env).await.unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 1);
        assert!(env.store.list()[0].parked.is_none());
    }

    #[tokio::test]
    async fn starts_close_together_count_once() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        for at in [0, 1, 2, DEFERRED_SPACING_MS - 1] {
            let env = env_at(&f, DEFERRED_SPACING_MS + at);
            reconcile_with(&env).await.unwrap();
            assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 1, "{at}");
            assert!(env.store.list()[0].parked.is_none());
        }
        let env = env_at(&f, 2 * DEFERRED_SPACING_MS);
        reconcile_with(&env).await.unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 2);
    }

    #[tokio::test]
    async fn a_clock_moved_back_does_not_stall_or_hurry_the_count() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        reconcile_with(&env_at(&f, 100 * DEFERRED_SPACING_MS))
            .await
            .unwrap();
        // Moved back, then set right a moment later: neither counts.
        reconcile_with(&env_at(&f, 1)).await.unwrap();
        reconcile_with(&env_at(&f, 100 * DEFERRED_SPACING_MS + 1))
            .await
            .unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 1);
        // Moved back for good: the spacing runs from the first start seen there.
        reconcile_with(&env_at(&f, DEFERRED_SPACING_MS))
            .await
            .unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 1);
        reconcile_with(&env_at(&f, DEFERRED_SPACING_MS + 1))
            .await
            .unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 2);
    }

    /// A start at `ms` whose check does not run.
    fn env_at(f: &Fixture, ms: u64) -> ReconcileEnv {
        ReconcileEnv {
            clock: Arc::new(At(ms)),
            ..env_for(f, Fake::passing().transient(true))
        }
    }

    struct At(u64);

    impl Clock for At {
        fn now_ms(&self) -> u64 {
            self.0
        }
    }

    fn unix_later(ms: u64) -> u64 {
        SystemClock.now_ms() + ms
    }

    #[tokio::test]
    async fn a_start_cut_off_after_resuming_keeps_the_count() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        let env = env_for(&f, Fake::passing().transient(true));
        reconcile_with(&env).await.unwrap();
        // The next start made the generation active again and was killed during the check.
        resume_deferred(f.dir.path(), &env.store).unwrap();
        assert_eq!(env.store.active_generation(), Some(f.old_id));
        let env = env_at(&f, unix_later(DEFERRED_SPACING_MS));
        reconcile_with(&env).await.unwrap();
        assert_eq!(read_deferred(f.dir.path()).unwrap().attempts, 2);
    }

    #[tokio::test]
    async fn a_choice_made_in_settings_cancels_a_deferred_check() {
        let f = fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            IV,
        );
        let env = env_for(&f, Fake::passing().transient(true));
        reconcile_with(&env).await.unwrap();
        assert!(deferred_path(f.dir.path()).exists());
        // The user keeps the original code (Settings, with the agent down).
        crate::jsbuild::set_generation_offline(f.dir.path(), None).unwrap();
        assert!(!deferred_path(f.dir.path()).exists());
        let env = env_for(&f, Fake::passing());
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
        assert_eq!(env.store.active_generation(), None);
    }

    #[tokio::test]
    async fn a_start_with_no_overlay_or_a_matching_base_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(GenerationStore::open(dir.path()).unwrap());
        let ev = Fake::passing();
        let env = ReconcileEnv {
            root: dir.path().to_path_buf(),
            store: store.clone(),
            evaluator: ev.clone(),
            clock: Arc::new(SystemClock),
            disk: Default::default(),
        };
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
        // An overlay on the base it was made against.
        let commit = "c".repeat(40);
        write_base(dir.path(), &commit, IV, &[("src/a.ts", A0)]);
        let mut o = Overlay::default();
        o.files.insert(
            "src/a.ts".into(),
            OverlayEntry::Edited {
                bytes: A_EDIT.as_bytes().to_vec(),
                base_hash: hex_sha256(A0.as_bytes()),
            },
        );
        let id = store.install(&o, gen_meta(&commit, &commit)).unwrap();
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
        assert_eq!(store.active_generation(), Some(id));
        assert_eq!(ev.calls(), 0);
    }
}

/// The replay over the real pipeline: Rolldown in the converter, the engine, the smoke suite in a sandbox child.
#[cfg(all(test, feature = "test-hooks", feature = "convert-child"))]
mod pipeline_tests {
    use super::test_git;
    use super::*;
    use crate::broker::SystemClock;
    use crate::convert::ChildRunner;
    use crate::jsbuild::overlay::hex_sha256;
    use crate::jsbuild::test_support::{dist_base_tree, MemoCompiler};
    use crate::runtime_child::{DesktopSpawner, ProcessSandbox};
    use std::time::Duration;

    fn candidate_env() -> Arc<CandidateEnv> {
        Arc::new(CandidateEnv {
            converter: Arc::new(ChildRunner::beside_current_exe()),
            compiler: Arc::new(MemoCompiler),
            sandbox: Arc::new(ProcessSandbox::new(Arc::new(
                DesktopSpawner::beside_current_exe(),
            ))),
            boot_timeout: Duration::from_secs(60),
        })
    }

    /// The real base on disk as an installed base, with a manifest of `commit`.
    fn install_real_base(root: &Path, tree: &Tree, commit: &str) -> BaseTree {
        let dir = root.join("js").join("base");
        let _ = std::fs::remove_dir_all(&dir);
        let mut m = BaseManifest {
            files: Default::default(),
            build_commit: commit.into(),
            repo_commit: commit.into(),
            interface_version: crate::agent::INTERFACE_VERSION,
            rolldown: pidroid_bundle::ROLLDOWN_VERSION.into(),
            quickjs: "q".into(),
        };
        for (p, bytes) in &tree.files {
            let at = dir.join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
            m.files.insert(p.clone(), hex_sha256(bytes));
        }
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
        std::fs::write(
            dir.join(crate::resources::STAMP),
            super::super::source::BASE_SHA256,
        )
        .unwrap();
        BaseTree { dir, manifest: m }
    }

    /// The real base's `src` as a commit of the store at `root`, with `readme` as its README.
    fn base_commit(root: &Path, tree: &Tree, readme: &str) -> String {
        let store = repo::store_dir(root);
        let mut files: Vec<(String, Vec<u8>)> = tree
            .files
            .iter()
            .filter(|(p, _)| p.starts_with("src/"))
            .map(|(p, b)| (format!("runtime-js/{p}"), b.clone()))
            .collect();
        files.push(("README.md".into(), readme.as_bytes().to_vec()));
        test_git::commit(
            &store,
            &[],
            files.iter().map(|(p, b)| (p.as_str(), b.as_slice())),
            "PiDroid",
        )
    }

    /// The real base before and after an update that changes only the README, and a user commit on the old one that
    /// appends `append` to `path`. Reconciled, then written.
    async fn reconcile_edit(path: &str, append: &str) -> (Reconciled, Option<StartReport>) {
        let Some(base) = dist_base_tree() else {
            panic!("no real tree")
        };
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(GenerationStore::open(dir.path()).unwrap());
        test_git::init(&repo::store_dir(dir.path()));
        let old_base = base_commit(dir.path(), base, "one\n");
        let new_commit = base_commit(dir.path(), base, "two\n");
        let mut edited = base.clone();
        edited
            .files
            .get_mut(path)
            .unwrap()
            .extend_from_slice(append.as_bytes());
        let mut files: Vec<(String, Vec<u8>)> = edited
            .files
            .iter()
            .filter(|(p, _)| p.starts_with("src/"))
            .map(|(p, b)| (format!("runtime-js/{p}"), b.clone()))
            .collect();
        files.push(("README.md".into(), b"one\n".to_vec()));
        let tip = test_git::commit(
            &repo::store_dir(dir.path()),
            &[&old_base],
            files.iter().map(|(p, b)| (p.as_str(), b.as_slice())),
            "edit",
        );
        let mut o = Overlay::default();
        o.files.insert(
            path.to_string(),
            super::super::overlay::OverlayEntry::Edited {
                bytes: edited.files[path].clone(),
                base_hash: hex_sha256(&base.files[path]),
            },
        );
        store
            .install(
                &o,
                GenMeta {
                    base_commit: old_base,
                    commit: tip,
                    interface: crate::agent::INTERFACE_VERSION,
                    created_ms: 1,
                    smoke: Default::default(),
                    snapshot_digest: "d".into(),
                    description: "edit".into(),
                    changes: Vec::new(),
                },
            )
            .unwrap();
        let new_base = install_real_base(dir.path(), base, &new_commit);
        let env = ReconcileEnv {
            root: dir.path().to_path_buf(),
            store: store.clone(),
            evaluator: candidate_env(),
            clock: Arc::new(SystemClock),
            disk: Default::default(),
        };
        let (_, overlay, meta) = store.read_active().unwrap().unwrap();
        let rec = reconcile(&env, &meta, &overlay, &new_base).await;
        let report = reconcile_with(&env).await.unwrap();
        (rec, report)
    }

    #[tokio::test]
    async fn a_replayed_edit_passes_the_real_smoke_suite_and_becomes_the_new_generation() {
        let (rec, report) =
            reconcile_edit("src/interface-version.ts", "\n// kept across the update\n").await;
        assert_eq!(rec.outcome, Outcome::Applied);
        assert!(rec.candidate.as_ref().is_some_and(|c| c.passed));
        let report = report.unwrap();
        assert!(report.generation.is_some());
        assert!(matches!(report.notice, Some(UpdateNotice::Applied { .. })));
    }

    #[tokio::test]
    async fn a_replayed_edit_that_does_not_start_boots_the_base() {
        let (rec, report) = reconcile_edit(
            "src/interface-version.ts",
            "\nthrow new Error(\"broken on purpose\");\n",
        )
        .await;
        // The code's own failure (the edit does not compile): a missing sandbox binary or a converter timeout is `Deferred`,
        // never this.
        assert!(
            matches!(&rec.outcome, Outcome::Failed(why) if why.contains("did not compile")),
            "{:?}",
            rec.outcome
        );
        let report = report.unwrap();
        assert!(report.generation.is_none());
        assert!(matches!(report.notice, Some(UpdateNotice::Failed { .. })));
    }
}
