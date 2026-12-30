//! Takes a stored source proposal back after the process or the agent ended. [`recover`] reads the pinned commit again
//! from Rust's own copy of the repository (never the working copy), checks it against the stored digest and the source
//! installed now, and puts it back where it was. The candidate build is not stored: an evaluation cut off before its
//! card showed is run again by [`evaluate_again`], and an approved change is built again ([`build_approved`]) before
//! its install. A failure that may not last (a busy disk, a sandbox that did not start) leaves it stored for another try, up to the
//! agent's limit.

use std::path::Path;
use std::sync::Arc;

use gix::ObjectId;

use super::candidate::{evaluate_candidate, CandidateEnv, CandidateReport};
use super::card::{card, diff_sides};
use super::generations::GenerationStore;
use super::git;
use super::proposal::{
    commit_overlay, is_current_on_disk, left_out, load_effective, ProposedCommit, Published,
    SourceProposals, StagedSource,
};
use super::proposal_store::{Row, State};
use super::repo::store_dir;
use super::source::BaseTree;
use crate::policy::PolicyError;
use crate::review::diff;

/// What the user is told when a stored proposal cannot be taken back. Rust's own text.
pub(crate) const CHANGED: &str = "PiDroid's source changed after a code change was proposed, so that proposal was dropped. Ask the assistant to propose it again.";
/// As [`CHANGED`], for a proposal an earlier release was waiting on when PiDroid was updated.
pub(crate) const UPDATED: &str = "PiDroid was updated, and the change was made for the version before. Ask the assistant to propose it again.";
const UNREADABLE: &str = "A proposed code change could not be read back after PiDroid restarted, so it was dropped. Ask the assistant to propose it again.";
const FAILED: &str = "A proposed code change did not pass its checks when PiDroid ran them again, so it was dropped. Ask the assistant to propose it again.";
const GAVE_UP: &str = "PiDroid could not check a proposed code change after several tries, so it was dropped. Ask the assistant to propose it again.";

/// An evaluation that was cut off, for [`evaluate_again`].
pub(crate) struct Unfinished {
    seq: u64,
    staged: StagedSource,
}

/// Takes back the proposal stored in `proposals`, if any, and returns the evaluation left to finish. `dropped` is
/// told why, before the row goes, when it cannot be taken back. Call it after reconciliation, which can change the
/// active generation a proposal is based on.
pub(crate) fn recover(
    root: &Path,
    proposals: &SourceProposals,
    dropped: &dyn Fn(&str),
) -> Option<Unfinished> {
    let store = proposals.store()?;
    let drop_stored = |why: Option<&'static str>| {
        if let Some(why) = why {
            dropped(why);
        }
        if let Err(e) = store.remove() {
            log::error!(target: "pidroid::jsbuild", "removing the pending source change: {e}");
        }
        None
    };
    let row = match store.load() {
        Ok(row) => row?,
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "reading the pending source change: {e}");
            return match e {
                PolicyError::Corrupt(_) => drop_stored(Some(UNREADABLE)),
                PolicyError::Sqlite(_) => None,
            };
        }
    };
    let installed = |digest: &str, of: Option<u64>| {
        GenerationStore::peek_or_empty(root)
            .list()
            .iter()
            .any(|g| of.is_none_or(|id| g.id == id) && g.meta.snapshot_digest == digest)
    };
    // An earlier release's proposal cannot be taken back. Any generation counts as installing it: an update may have
    // carried the change over and made another one active.
    if row.legacy {
        return drop_stored((!installed(&row.digest, None)).then_some(UPDATED));
    }
    let eff = match load_effective(root) {
        Ok(eff) => eff,
        // Left stored: the next start may read the installed source.
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "recovering the pending source change: {e}");
            return None;
        }
    };
    if row.base_commit != eff.manifest.repo_commit || row.based_on != eff.generation {
        // The process can end between installing the change and dropping its row: that one is done.
        let done = eff
            .generation
            .is_some_and(|id| installed(&row.digest, Some(id)));
        return drop_stored((!done).then_some(CHANGED));
    }
    let (state, card) = (row.state, row.card.clone());
    let store_repo = match git::open_isolated(&store_dir(root)) {
        Ok(r) => r,
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "opening the source store: {e}");
            return None;
        }
    };
    match read_back(&store_repo, row, &eff.manifest.files) {
        Ok(staged) => {
            let seq = proposals.restore(staged.clone(), card, state);
            (state == State::Evaluating).then_some(Unfinished { seq, staged })
        }
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "reading the proposed commit again: {e}");
            drop_stored(Some(UNREADABLE))
        }
    }
}

/// `row`'s proposal, its files read from Rust's store and checked against the stored digest.
fn read_back(
    store: &gix::Repository,
    row: Row,
    manifest: &std::collections::BTreeMap<String, String>,
) -> Result<StagedSource, String> {
    let oid = |hex: &str| ObjectId::from_hex(hex.as_bytes()).map_err(|e| e.to_string());
    let (overlay, _) = commit_overlay(store, oid(&row.base_commit)?, oid(&row.commit)?, manifest)
        .map_err(|e| format!("{e:?}"))?;
    let digest = overlay.digest();
    if crate::ext::store::hex(&digest) != row.digest {
        return Err("its files are not the ones that were proposed".into());
    }
    Ok(StagedSource {
        id: row.id,
        origin: row.origin,
        description: row.description,
        proposed: Arc::new(ProposedCommit {
            overlay,
            digest,
            commit: row.commit,
            messages: row.messages,
            unlisted_commits: row.unlisted_commits,
            outside_src: row.outside_src,
        }),
        based_on: row.based_on,
        base_commit: row.base_commit,
    })
}

/// The two sides of `staged`'s diff against the source installed now ([`diff_sides`]). It reads and hashes the installed
/// files.
pub(crate) fn proposal_sides(
    root: &Path,
    staged: &StagedSource,
) -> Result<(diff::Files, diff::Files), String> {
    let (base, effective) = base_tree(root)?;
    let candidate = staged
        .proposed
        .overlay
        .apply(&base)
        .map_err(|e| format!("the edits do not apply to the base: {e}"))?;
    Ok(diff_sides(&effective.tree, &candidate))
}

/// The installed base's whole tree.
fn base_tree(root: &Path) -> Result<(pidroid_bundle::Tree, super::proposal::Effective), String> {
    let effective = load_effective(root)?;
    let base = BaseTree {
        dir: root.join("js").join("base"),
        manifest: effective.manifest.clone(),
    }
    .load_tree_verified()
    .map_err(|e| format!("reading the installed source failed: {e}"))?;
    Ok((base, effective))
}

/// Builds and smoke tests `staged` as the first proposal did.
async fn evaluate(
    env: &CandidateEnv,
    root: &Path,
    staged: &StagedSource,
    base: &pidroid_bundle::Tree,
) -> CandidateReport {
    let generations = GenerationStore::peek_or_empty(root);
    evaluate_candidate(env, staged, &generations, &staged.base_commit, base).await
}

impl Unfinished {
    /// Stops trying: drops the proposal. `Some` is what to tell the user, unless a newer one replaced it.
    pub fn give_up(self, proposals: &SourceProposals) -> Option<&'static str> {
        proposals.abandon(self.seq).then_some(GAVE_UP)
    }
}

/// How [`evaluate_again`] ended.
pub(crate) enum Again {
    /// The card shows, or the proposal is gone: with what to tell the user when it was dropped.
    Done(Option<&'static str>),
    /// Try later: it is still stored.
    Retry(Unfinished),
}

/// Finishes an evaluation that was cut off, and shows its card.
pub(crate) async fn evaluate_again(
    env: &CandidateEnv,
    root: &Path,
    proposals: &SourceProposals,
    unfinished: Unfinished,
) -> Again {
    if !proposals.is_latest(unfinished.seq) {
        return Again::Done(None);
    }
    let (base, effective) = match base_tree(root) {
        Ok(t) => t,
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "checking the proposed change again: {e}");
            return Again::Retry(unfinished);
        }
    };
    let Unfinished { seq, staged } = &unfinished;
    if !is_current_on_disk(staged, root) {
        return Again::Done(proposals.abandon(*seq).then_some(CHANGED));
    }
    let report = evaluate(env, root, staged, &base).await;
    if report.retryable {
        return Again::Retry(unfinished);
    }
    let built = match report.failure_text() {
        Some(why) => Err(why),
        None => card(
            staged,
            &effective.tree,
            &base,
            &report,
            &staged.base_commit,
            root,
        )
        .map(|mut card| {
            card.leaves_out =
                left_out(root, &effective.manifest, &staged.proposed).map(|(left, _)| left);
            card
        }),
    };
    match built {
        Ok(built) => {
            match proposals.publish(*seq, built, report, |s| is_current_on_disk(s, root)) {
                Ok(Published::Stale) => Again::Done(Some(CHANGED)),
                Ok(Published::Shown | Published::Replaced) => Again::Done(None),
                Err(_) => Again::Retry(unfinished),
            }
        }
        Err(why) => {
            log::warn!(target: "pidroid::jsbuild", "the proposed change did not pass again: {why}");
            Again::Done(proposals.abandon(*seq).then_some(FAILED))
        }
    }
}

/// Why [`build_approved`] has no candidate to install.
pub(crate) enum BuildFailure {
    /// Try later: the approval is kept.
    Retry(String),
    /// The approval is used up.
    Failed(String),
}

/// Builds the approved change again when its candidate was lost with the process. On the `last` try a failure that
/// may not last uses the approval up too, so a phone that never builds it does not refuse every later proposal.
pub(crate) async fn build_approved(
    env: &CandidateEnv,
    root: &Path,
    proposals: &SourceProposals,
    last: bool,
) -> Result<(), BuildFailure> {
    let Some((seq, staged)) = proposals.approved_unbuilt() else {
        return Ok(());
    };
    let (why, retryable) = match base_tree(root) {
        Ok((base, _)) => {
            let report = evaluate(env, root, &staged, &base).await;
            let Some(why) = report.failure_text() else {
                proposals.built(seq, report);
                return Ok(());
            };
            (why, report.retryable)
        }
        Err(why) => (why, true),
    };
    if retryable && !last {
        return Err(BuildFailure::Retry(why));
    }
    if let Some(approved) = proposals.take_approved() {
        proposals.finish_approved(&approved.id);
    }
    Err(BuildFailure::Failed(format!(
        "PiDroid could not build the change again: {why}"
    )))
}
