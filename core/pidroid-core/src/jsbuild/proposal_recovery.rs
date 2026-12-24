//! Takes a stored source proposal back after the process or the agent ended. [`recover`] reads the pinned commit again
//! from Rust's own copy of the repository (never the working copy), checks it against the stored digest and the source
//! installed now, and puts it back where it was. The candidate build is not stored: an evaluation cut off before its
//! card showed is run again by [`evaluate_again`], and an approved change is built again ([`build_approved`]) before
//! its install.

use std::path::Path;
use std::sync::Arc;

use gix::ObjectId;

use super::candidate::{evaluate_candidate, CandidateEnv, CandidateReport};
use super::card::card;
use super::generations::GenerationStore;
use super::git;
use super::proposal::{commit_overlay, load_effective, ProposedCommit, SourceProposals, StagedSource};
use super::proposal_store::{Row, State};
use super::repo::store_dir;
use super::source::BaseTree;

/// What the user is told when a stored proposal cannot be taken back. Rust's own text.
const CHANGED: &str = "PiDroid's source changed after a code change was proposed, so that proposal was dropped. Ask the assistant to propose it again.";
const UNREADABLE: &str = "A proposed code change could not be read back after PiDroid restarted, so it was dropped. Ask the assistant to propose it again.";
const FAILED: &str = "A proposed code change did not pass its checks when PiDroid ran them again, so it was dropped. Ask the assistant to propose it again.";

/// An evaluation that was cut off, for [`evaluate_again`].
pub(crate) struct Unfinished {
    seq: u64,
    staged: StagedSource,
}

/// What [`recover`] leaves to do.
#[derive(Default)]
pub(crate) struct Recovered {
    pub unfinished: Option<Unfinished>,
    /// Set when the proposal was dropped: what to tell the user.
    pub dropped: Option<&'static str>,
}

/// Takes back the proposal stored in `proposals`, if any. Call it after reconciliation, which can change the active
/// generation a proposal is based on.
pub(crate) fn recover(root: &Path, proposals: &SourceProposals) -> Recovered {
    let Some(store) = proposals.store() else {
        return Recovered::default();
    };
    let drop_stored = |why: Option<&'static str>| {
        if let Err(e) = store.remove() {
            log::error!(target: "pidroid::jsbuild", "removing the pending source change: {e}");
        }
        Recovered {
            unfinished: None,
            dropped: why,
        }
    };
    let row = match store.load() {
        Ok(Some(row)) => row,
        Ok(None) => return Recovered::default(),
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "reading the pending source change: {e}");
            return drop_stored(Some(UNREADABLE));
        }
    };
    let eff = match load_effective(root) {
        Ok(eff) => eff,
        // Left stored: the next start may read the installed source.
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "recovering the pending source change: {e}");
            return Recovered::default();
        }
    };
    if row.base_commit != eff.manifest.repo_commit || row.based_on != eff.generation {
        // The process can end between installing the change and dropping its row: that one is done.
        let installed = GenerationStore::peek_or_empty(root)
            .list()
            .iter()
            .any(|g| Some(g.id) == eff.generation && g.meta.snapshot_digest == row.digest);
        return drop_stored((!installed).then_some(CHANGED));
    }
    let (state, card) = (row.state, row.card.clone());
    match read_back(root, row, &eff.manifest.files) {
        Ok(staged) => {
            let seq = proposals.restore(staged.clone(), card, state);
            Recovered {
                unfinished: (state == State::Evaluating).then_some(Unfinished { seq, staged }),
                dropped: None,
            }
        }
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "reading the proposed commit again: {e}");
            drop_stored(Some(UNREADABLE))
        }
    }
}

/// `row`'s proposal, its files read from Rust's store and checked against the stored digest.
fn read_back(
    root: &Path,
    row: Row,
    manifest: &std::collections::BTreeMap<String, String>,
) -> Result<StagedSource, String> {
    let oid = |hex: &str| ObjectId::from_hex(hex.as_bytes()).map_err(|e| e.to_string());
    let store = git::open_isolated(&store_dir(root)).map_err(|e| e.to_string())?;
    let (overlay, _) = commit_overlay(&store, oid(&row.base_commit)?, oid(&row.commit)?, manifest)
        .map_err(|e| format!("{e:?}"))?;
    let digest = overlay.digest();
    if crate::ext::store::hex(&digest) != row.digest {
        return Err("its files are not the ones that were proposed".into());
    }
    Ok(StagedSource {
        description: row.description,
        proposed: Arc::new(ProposedCommit {
            overlay,
            digest,
            commit: row.commit,
            messages: row.messages,
            outside_src: row.outside_src,
        }),
        based_on: row.based_on,
        base_commit: row.base_commit,
    })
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

/// Finishes an evaluation that was cut off, and shows its card. `Some` is what to tell the user when it was dropped.
pub(crate) async fn evaluate_again(
    env: &CandidateEnv,
    root: &Path,
    proposals: &SourceProposals,
    unfinished: Unfinished,
) -> Option<&'static str> {
    let Unfinished { seq, staged } = unfinished;
    let (base, effective) = match base_tree(root) {
        Ok(t) => t,
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "checking the proposed change again: {e}");
            return None;
        }
    };
    let report = evaluate(env, root, &staged, &base).await;
    let shown = match report.failure_text() {
        Some(why) => Err(why),
        None => card(&staged, &effective.tree, &base, &report, &staged.base_commit)
            .and_then(|built| proposals.publish(seq, built, report)),
    };
    match shown {
        Ok(_) => None,
        Err(why) => {
            log::warn!(target: "pidroid::jsbuild", "the proposed change did not pass again: {why}");
            proposals.abandon(seq);
            Some(FAILED)
        }
    }
}

/// Builds the approved change again when its candidate was lost with the process. `Err` is why it cannot be installed;
/// the approval is then used up.
pub(crate) async fn build_approved(
    env: &CandidateEnv,
    root: &Path,
    proposals: &SourceProposals,
) -> Result<(), String> {
    let Some((seq, staged)) = proposals.approved_unbuilt() else {
        return Ok(());
    };
    let why = match base_tree(root) {
        Ok((base, _)) => {
            let report = evaluate(env, root, &staged, &base).await;
            match report.failure_text() {
                None => {
                    proposals.built(seq, report);
                    return Ok(());
                }
                Some(why) => why,
            }
        }
        Err(e) => e,
    };
    if let Some(approved) = proposals.take_approved() {
        proposals.finish_approved(&approved.id);
    }
    Err(format!("PiDroid could not build the change again: {why}"))
}
