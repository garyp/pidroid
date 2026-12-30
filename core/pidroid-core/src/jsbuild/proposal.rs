//! The agent's source-editing host function: `source_propose` turns a commit of the PiDroid repository in
//! `/files/repos/pidroid` into an [`Overlay`] ([`propose_commit`]) and stages it. Only the `source-edit` built-in may
//! call it (`BadHandle` otherwise), as only `extension-install` calls `ext_propose` ([`crate::ext::proposal`]).
//!
//! The working copy is the agent's and untrusted, refs included. Rust reads it with [`git::open_isolated`], resolves
//! the named ref to a commit id and checks that commit against the shipped commit
//! ([`BaseManifest::repo_commit`], from the APK): the shipped commit must be among its ancestors, the commits since
//! it are copied into Rust's own store ([`super::repo::store_dir`]) with every object hashed again ([`git::import`]),
//! and the overlay is the difference between the two trees' `runtime-js/src`, read from the store. The result is
//! pinned with a digest: the candidate build, the approval card and the install all use that [`ProposedCommit`],
//! never the working copy as it is later.
//!
//! The overlay is the whole difference from the shipped commit (the active generation's edits are in it only if the
//! commit has them), so a proposal replaces the active generation rather than adding to it. Overlay paths are
//! `src/...`: the commit's `runtime-js/` prefix is stripped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gix::bstr::ByteSlice;
use gix::ObjectId;
use pidroid_bundle::Tree;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use super::candidate::{evaluate_candidate, CandidateEnv, CandidateReport};
use super::card::{card, new_id, LeftOut, SourceCard};
use super::generations::GenerationStore;
use super::git::{self, Entry, GitError, ImportCaps};
use super::overlay::{hex_sha256, Overlay, OverlayEntry, OverlayError};
use super::proposal_store::{ProposalStore, State};
use super::reconcile::check_waiting;
use super::repo::{base_tag, rebased_ref, store_dir, WORKING_COPY};
use super::source::{BaseManifest, BaseTree};
use crate::broker::capability::FsOp;
use crate::broker::Broker;
use crate::ext::proposal::proposal_origin;
use crate::review::Origin;
use crate::runtime::{json_host_fn, HostFn};
use crate::vfs::Vfs;

/// The built-in allowed to call `source_propose`.
pub const PROPOSER: &str = "source-edit";
/// Longest proposal description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 300;
/// What `source_propose` says when the commit's source is what already runs.
pub const NO_CHANGE: &str = "this commit's runtime-js/src is the same as what runs now";
/// Most commits between the shipped commit and a proposed one.
const MAX_COMMITS: usize = 1000;
/// Most commit messages on the card.
pub const MAX_MESSAGES: usize = 20;
/// Longest commit message line kept, in characters; a cut one says so.
const MAX_MESSAGE_CHARS: usize = 200;
/// The directory of the repository PiDroid's JS lives in.
const JS_DIR: &str = "runtime-js/";
/// The directory whose files are installed.
const SRC_DIR: &str = "runtime-js/src";

/// A proposed commit as one pinned value: `overlay` is the whole overlay the candidate would install (the commit's
/// `runtime-js/src` against the shipped commit's), and `digest` is [`Overlay::digest`] of it, taken once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposedCommit {
    pub overlay: Overlay,
    pub digest: [u8; 32],
    /// The commit's id, 40 hex digits.
    pub commit: String,
    /// The first lines of the commit messages since the shipped commit, oldest first: the newest [`MAX_MESSAGES`], each
    /// cut to 200 characters and marked when longer. Untrusted text.
    pub messages: Vec<String>,
    /// How many earlier commits `messages` does not list.
    pub unlisted_commits: usize,
    /// How many files anywhere in the repository but outside `runtime-js/src` the commit changes against the shipped
    /// commit. They are not installed.
    pub outside_src: usize,
}

impl ProposedCommit {
    /// The digest's first 12 hex digits, as the cards show it.
    pub fn digest12(&self) -> String {
        self.digest
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// A proposal of `overlay` with no commit behind it, for the tests of what comes after the proposal.
    #[cfg(test)]
    pub(crate) fn for_test(overlay: Overlay) -> Self {
        Self {
            digest: overlay.digest(),
            overlay,
            commit: String::new(),
            messages: Vec::new(),
            unlisted_commits: 0,
            outside_src: 0,
        }
    }
}

/// One source proposal, read from a commit and waiting for the build and the user.
#[derive(Clone, Debug)]
pub struct StagedSource {
    /// Names its review and its card: random, and new for every proposal.
    pub id: String,
    /// The conversation and tool call that proposed it.
    pub origin: Origin,
    pub description: String,
    pub proposed: Arc<ProposedCommit>,
    /// The active generation when the commit was proposed (`None`: the base alone). The proposal is only right while the
    /// same one is active: the card diffs against it and installing replaces it.
    pub based_on: Option<u64>,
    /// The shipped commit the overlay is against (`BaseManifest::repo_commit`).
    pub base_commit: String,
}

impl StagedSource {
    /// Whether the proposal still matches what is installed: the same generation is active and the
    /// shipped commit is the same. The candidate build asks before building and the install again before installing.
    pub fn is_current(&self, store: &GenerationStore, base_commit: &str) -> bool {
        self.based_on == store.active_generation() && self.base_commit == base_commit
    }
}

/// What the user is asked: the card, and what Install would install ([`super::install`]).
#[derive(Clone, Debug)]
pub struct Pending {
    pub card: Arc<SourceCard>,
    pub staged: StagedSource,
    /// The passed candidate (its bundle is what Install caches). `None` for a proposal read back from the disk, whose
    /// candidate is built again before its install.
    pub report: Option<CandidateReport>,
}

/// A proposal the user answered Install to, waiting for [`super::install::install_snapshot`].
#[derive(Clone, Debug)]
pub struct Approved {
    /// The card's id: what the install is asked for.
    pub id: String,
    pub staged: StagedSource,
    /// `None` until [`SourceProposals::built`] gives it.
    pub report: Option<CandidateReport>,
}

/// What [`SourceProposals::publish`] did with a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Published {
    Shown,
    /// A newer proposal replaced this one.
    Replaced,
    /// The installed source moved on, so the proposal was dropped.
    Stale,
}

/// What `source_propose` says while the user's approval of an earlier change waits to be installed.
pub const APPROVAL_WAITING: &str = "An earlier change was approved by the user and is waiting to be installed (it installs when the agent is idle), so no new change can be proposed yet. Wait for it to be installed, then propose again.";

/// Why [`SourceProposals::answer`] did not record the answer. The text is the user's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AnswerError {
    #[error("That change is no longer waiting for an answer.")]
    NotWaiting,
    #[error("PiDroid could not save your answer. Try again.")]
    NotSaved,
    #[error(
        "PiDroid's source changed after this change was prepared, so it was not installed. Ask the assistant to propose it again."
    )]
    Stale,
}

#[derive(Default)]
struct Slot {
    /// Moves on every [`SourceProposals::stage`]: what ties an evaluation's result to its proposal.
    seq: u64,
    staged: Option<StagedSource>,
    pending: Option<Pending>,
    approved: Option<Approved>,
    /// Set from [`SourceProposals::take_approved`] to [`SourceProposals::finish_approved`].
    installing: bool,
}

/// The staged source proposal, its card and the user's answer. One at a time: a new proposal replaces the old one,
/// whose card goes and whose answer is then refused. With a store ([`Self::persistent`]) each step is on the disk
/// before it shows, so the next process has it ([`super::proposal_recovery`]).
pub struct SourceProposals {
    slot: Mutex<Slot>,
    changes: watch::Sender<u64>,
    store: Option<ProposalStore>,
}

impl Default for SourceProposals {
    /// In memory only.
    fn default() -> Self {
        Self {
            slot: Mutex::new(Slot::default()),
            changes: watch::Sender::new(0),
            store: None,
        }
    }
}

/// What a step that could not be stored says to the agent.
fn not_saved(e: crate::policy::PolicyError) -> String {
    log::error!(target: "pidroid::jsbuild", "saving the pending source change: {e}");
    "PiDroid could not save the proposed change. Try again.".into()
}

impl SourceProposals {
    /// Proposals kept in `policy.db`.
    pub(crate) fn persistent(policy: Arc<crate::policy::PolicyStore>, diffs: PathBuf) -> Self {
        Self {
            store: Some(ProposalStore::new(policy, diffs)),
            ..Self::default()
        }
    }

    pub(crate) fn store(&self) -> Option<&ProposalStore> {
        self.store.as_ref()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changed(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    /// Bumped by every change of the card or the answer, for the Inbox.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Removes the stored proposal. One that stays is only read again, and refused again, at the next start.
    fn forget(&self) {
        if let Some(Err(e)) = self.store.as_ref().map(ProposalStore::remove) {
            log::error!(target: "pidroid::jsbuild", "removing the pending source change: {e}");
        }
    }

    /// Takes back a stored proposal as `state` left it, without writing it again. Returns its ticket.
    pub(crate) fn restore(
        &self,
        staged: StagedSource,
        card: Option<SourceCard>,
        state: State,
    ) -> u64 {
        let mut slot = self.lock();
        slot.seq += 1;
        let seq = slot.seq;
        match (state, card) {
            (State::Approved, Some(card)) => {
                slot.approved = Some(Approved {
                    id: card.id,
                    staged,
                    report: None,
                });
            }
            (State::Waiting, Some(card)) => {
                slot.staged = Some(staged.clone());
                slot.pending = Some(Pending {
                    card: Arc::new(card),
                    staged,
                    report: None,
                });
            }
            _ => slot.staged = Some(staged),
        }
        drop(slot);
        self.changed();
        seq
    }

    /// Stages `s`, replacing everything of an earlier proposal (its card, its answer). Returns the ticket
    /// [`Self::publish`] and [`Self::abandon`] take.
    ///
    /// Refused while an approved change waits for its install ([`Self::take_approved`]): the user's approval is
    /// never dropped by a later proposal, so the agent waits for the install first.
    pub fn stage(&self, s: StagedSource) -> Result<u64, String> {
        let mut slot = self.lock();
        if slot.approved.is_some() || slot.installing {
            return Err(APPROVAL_WAITING.into());
        }
        if let Some(store) = &self.store {
            store.stage(&s).map_err(not_saved)?;
        }
        slot.seq += 1;
        slot.staged = Some(s);
        slot.pending = None;
        let seq = slot.seq;
        drop(slot);
        self.changed();
        Ok(seq)
    }

    pub fn current(&self) -> Option<StagedSource> {
        self.lock().staged.clone()
    }

    /// Shows `card` for the proposal of ticket `seq`, which passed with `report`, if the installed source is still the
    /// one it was made on (`current`): the source can be switched while the candidate is evaluated, and a proposal made
    /// on source that no longer runs is dropped. `Err` when it could not be stored: nothing is shown then.
    pub fn publish(
        &self,
        seq: u64,
        card: SourceCard,
        report: CandidateReport,
        current: impl FnOnce(&StagedSource) -> bool,
    ) -> Result<Published, String> {
        let mut slot = self.lock();
        let Some(staged) = slot.staged.clone().filter(|_| slot.seq == seq) else {
            return Ok(Published::Replaced);
        };
        // Under the lock: a switch writes the disk and then takes it to withdraw a card, so none slips between.
        if !current(&staged) {
            slot.staged = None;
            self.forget();
            drop(slot);
            self.changed();
            return Ok(Published::Stale);
        }
        if let Some(store) = &self.store {
            store.show(&card).map_err(not_saved)?;
        }
        slot.pending = Some(Pending {
            card: Arc::new(card),
            staged,
            report: Some(report),
        });
        drop(slot);
        self.changed();
        Ok(Published::Shown)
    }

    /// Replaces the waiting card of the same id with `card`; nothing when that one no longer waits.
    pub(crate) fn recard(&self, card: SourceCard) -> Result<(), String> {
        let mut slot = self.lock();
        let Some(pending) = slot.pending.as_mut().filter(|p| p.card.id == card.id) else {
            return Ok(());
        };
        if let Some(store) = &self.store {
            store.recard(&card).map_err(not_saved)?;
        }
        pending.card = Arc::new(card);
        drop(slot);
        self.changed();
        Ok(())
    }

    /// Whether no newer proposal replaced the one of ticket `seq`.
    pub(crate) fn is_latest(&self, seq: u64) -> bool {
        self.lock().seq == seq
    }

    /// Drops proposal `seq` (its candidate failed), unless a newer one replaced it; `true` when it was dropped.
    pub fn abandon(&self, seq: u64) -> bool {
        let mut slot = self.lock();
        if slot.seq == seq {
            slot.staged = None;
            slot.pending = None;
            slot.approved = None;
            self.forget();
            drop(slot);
            self.changed();
            return true;
        }
        false
    }

    /// The card the Inbox shows, if one waits.
    pub fn card(&self) -> Option<Arc<SourceCard>> {
        self.lock().pending.as_ref().map(|p| p.card.clone())
    }

    /// The review of the card that waits, as `policy.db` has it.
    pub(crate) fn waiting_review(&self) -> Option<crate::review::Review> {
        let card = self.card()?;
        match self.store.as_ref()?.review(&card.id) {
            Ok(review) => review,
            Err(e) => {
                log::error!(target: "pidroid::jsbuild", "reading the pending source change: {e}");
                None
            }
        }
    }

    /// The proposal of card `id`, while it waits.
    pub(crate) fn waiting_proposal(&self, id: &str) -> Option<StagedSource> {
        let slot = self.lock();
        let pending = slot.pending.as_ref().filter(|p| p.card.id == id)?;
        Some(pending.staged.clone())
    }

    /// The card id of the approved proposal that waits for its install, if one does.
    pub fn approved_id(&self) -> Option<String> {
        self.lock().approved.as_ref().map(|a| a.id.clone())
    }

    /// The approved proposal whose candidate has yet to be built again, and its ticket.
    pub(crate) fn approved_unbuilt(&self) -> Option<(u64, StagedSource)> {
        let slot = self.lock();
        let approved = slot.approved.as_ref().filter(|a| a.report.is_none())?;
        Some((slot.seq, approved.staged.clone()))
    }

    /// Gives the approved proposal of ticket `seq` its rebuilt candidate.
    pub(crate) fn built(&self, seq: u64, report: CandidateReport) {
        let mut slot = self.lock();
        if slot.seq == seq {
            if let Some(approved) = slot.approved.as_mut() {
                approved.report = Some(report);
            }
        }
    }

    /// The proposal the user approved and nothing installed yet. Every install attempt takes it, whether it then
    /// succeeds or fails: while it stays, [`Self::stage`] refuses every new proposal. It stays stored until
    /// [`Self::finish_approved`], so a process that dies during the install tries it again.
    pub fn take_approved(&self) -> Option<Approved> {
        let taken = {
            let mut slot = self.lock();
            let taken = slot.approved.take();
            slot.installing |= taken.is_some();
            taken
        };
        if taken.is_some() {
            self.changed();
        }
        taken
    }

    /// The install of card `id` has ended, one way or the other.
    pub fn finish_approved(&self, id: &str) {
        self.lock().installing = false;
        if let Some(Err(e)) = self.store.as_ref().map(|s| s.remove_approved(id)) {
            log::error!(target: "pidroid::jsbuild", "removing the installed source change: {e}");
        }
    }

    /// Drops the waiting card if `current` no longer holds for its proposal (the installed source moved on); `true`
    /// when it did.
    pub(crate) fn withdraw_stale(&self, current: impl FnOnce(&StagedSource) -> bool) -> bool {
        let mut slot = self.lock();
        if slot.pending.as_ref().is_none_or(|p| current(&p.staged)) {
            return false;
        }
        slot.pending = None;
        slot.staged = None;
        self.forget();
        drop(slot);
        self.changed();
        true
    }

    /// Records the user's answer to the card `id`. Reject drops the proposal and tells the conversation that made it. Install checks, once more, that the
    /// installed source is still what the proposal was made on (`current`): when it is not, the proposal is dropped
    /// and the answer refused. Either way the card leaves the Inbox. An `id` that is not the pending card's (an
    /// answered or replaced one) is refused and changes nothing, as is an answer that cannot be stored.
    pub fn answer(
        &self,
        id: &str,
        install: bool,
        current: impl FnOnce(&StagedSource) -> bool,
    ) -> Result<(), AnswerError> {
        let mut slot = self.lock();
        let Some(p) = slot.pending.as_ref().filter(|p| p.card.id == id) else {
            return Err(AnswerError::NotWaiting);
        };
        let stale = install && !current(&p.staged);
        if let Some(store) = &self.store {
            let saved = if !install {
                store.dismiss(id)
            } else if stale {
                store.remove()
            } else {
                store.approve(id)
            };
            if let Err(e) = saved {
                log::error!(target: "pidroid::jsbuild", "saving the answer: {e}");
                return Err(AnswerError::NotSaved);
            }
        }
        let p = slot.pending.take().expect("checked above");
        slot.staged = None;
        if install && !stale {
            slot.approved = Some(Approved {
                id: p.card.id.clone(),
                staged: p.staged,
                report: p.report,
            });
        }
        drop(slot);
        self.changed();
        if stale {
            Err(AnswerError::Stale)
        } else {
            Ok(())
        }
    }
}

/// Whether `staged` still matches what is installed under `root` ([`StagedSource::is_current`]): read from disk, as
/// [`load_effective`] does.
pub(crate) fn is_current_on_disk(staged: &StagedSource, root: &Path) -> bool {
    let commit = std::fs::read(root.join("js").join("base").join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<BaseManifest>(&b).ok())
        .map(|m| m.repo_commit);
    match commit {
        Some(c) => staged.is_current(&GenerationStore::peek_or_empty(root), &c),
        None => false,
    }
}

/// The overlay's refusal as the agent reads it. A bad path says what a good one is.
fn overlay_error(e: OverlayError) -> String {
    match e {
        OverlayError::BadPath(p) => format!(
            "unsafe or unsupported path: {p}. A source file is under runtime-js/src and ends in .ts, .d.ts, .js, .mjs, .json, .md or .txt"
        ),
        e => e.to_string(),
    }
}

/// The first 12 digits of a commit id.
fn short(id: &str) -> &str {
    &id[..12.min(id.len())]
}

fn no_repository() -> String {
    format!("There is no PiDroid repository at {WORKING_COPY}.")
}

/// The refusal of a commit that does not descend from the shipped commit `base`. When the working copy `repo` has the
/// ref [`rebased_ref`] for `base`, which reconciliation writes when it carried the installed commits over to `base`,
/// the refusal names it (spec §4.5). The ref is only named, never read: the repository is untrusted.
/// The name (without `refs/`) of the ref under which the working copy holds the installed commits carried over to the
/// shipped commit `base`: `pidroid/rebased/<12 hex>` or, when that name was taken, one of the
/// `pidroid/rebased/<12 hex>-<tip 12 hex>` refs [`super::repo::add_rebased`] writes then (the last in name order).
fn rebased_ref_in(repo: &gix::Repository, base: &str) -> Option<String> {
    let plain = rebased_ref(base);
    if repo
        .try_find_reference(plain.as_str())
        .ok()
        .flatten()
        .is_some()
    {
        return Some(plain.trim_start_matches("refs/").to_string());
    }
    let prefix = format!("{plain}-");
    let refs = repo.references().ok()?;
    let mut names: Vec<String> = refs
        .prefixed("refs/pidroid/rebased/")
        .ok()?
        .filter_map(Result::ok)
        .map(|r| r.name().as_bstr().to_str_lossy().into_owned())
        .filter(|n| n.starts_with(&prefix))
        .collect();
    names.sort();
    names
        .pop()
        .map(|n| n.trim_start_matches("refs/").to_string())
}

fn not_a_descendant(repo: &gix::Repository, base: &str) -> String {
    if let Some(name) = rebased_ref_in(repo, base) {
        return format!(
            "This commit isn't based on the PiDroid version you have installed ({}). PiDroid already carried your installed commits over to it as {name}: move your branch there (cherry-pick any later commits onto it) and propose again.",
            short(base),
        );
    }
    format!(
        "This commit isn't based on the PiDroid version you have installed ({}). Rebase it onto the tag {} and propose again.",
        short(base),
        base_tag(base)
    )
}

/// The refusal of a commit whose change against its parent is larger than PiDroid walks.
fn too_large_commit(store: &gix::Repository, id: ObjectId) -> String {
    let subject = git::read_commit(store, id)
        .map(|c| format!(" \"{}\"", first_line(&c.message)))
        .unwrap_or_default();
    format!(
        "Commit {}{subject} changes too much to read: PiDroid compares at most {} files and folders (64 MiB of trees) per commit. Drop that commit from the branch (rebase without it) and propose again.",
        short(&id.to_string()),
        git::MAX_WALK_ENTRIES,
    )
}

/// A git failure as the agent reads it. The repository is untrusted, so what it says is only quoted, never acted on.
fn read_failed(e: GitError) -> String {
    match e {
        GitError::TooLarge => format!(
            "The repository is too large to read: a proposal may have at most {MAX_COMMITS} commits since the installed version and 64 MiB of new data."
        ),
        GitError::NotFound => "Part of the commit's history or files is missing from the repository, so it cannot be read. Check that the commit is complete (not a shallow or partial fetch) and propose again.".into(),
        GitError::MergeCommit(id) => format!("{id} is a merge commit; PiDroid reads only linear history. Rebase the commits without merges and propose again."),
        GitError::Refused(m) => format!("PiDroid will not read this repository: {m}."),
        GitError::Io(e) => format!("The repository could not be read: {e}."),
        GitError::Git(m) => format!("The repository could not be read: {m}."),
    }
}

/// Resolves `name` in the working copy to a commit id. `name` is a branch, a tag, `HEAD` or 40 hex digits and nothing
/// else (no revision syntax such as `HEAD~1`). A ref is only a convenience for the agent: the id it names is checked
/// against the shipped commit afterwards.
fn resolve_ref(repo: &gix::Repository, name: Option<&str>) -> Result<ObjectId, String> {
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("HEAD");
    let refused = || {
        format!(
            "\"{}\" is not a branch, a tag, HEAD or a 40-digit commit id. Name one of those (for example HEAD or main).",
            name.chars().take(80).collect::<String>().escape_debug()
        )
    };
    if name.len() == 40 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return ObjectId::from_hex(name.to_ascii_lowercase().as_bytes()).map_err(|_| refused());
    }
    let candidates = if name == "HEAD" {
        vec!["HEAD".to_string()]
    } else {
        let ok_chars = name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'));
        if !ok_chars
            || name.len() > 200
            || name.starts_with(['-', '/', '.'])
            || name.ends_with(['/', '.'])
            || name.contains("..")
            || name.contains("//")
            || name.ends_with(".lock")
        {
            return Err(refused());
        }
        vec![format!("refs/tags/{name}"), format!("refs/heads/{name}")]
    };
    for full in &candidates {
        match repo.try_find_reference(full.as_str()) {
            Ok(Some(reference)) => {
                return reference
                    .into_fully_peeled_id()
                    .map(|id| id.detach())
                    .map_err(|e| {
                        if name == "HEAD" {
                            // A branch that has no commit yet.
                            "The repository has no commits yet.".to_string()
                        } else {
                            format!("The reference {name} could not be read: {e}.")
                        }
                    });
            }
            Ok(None) => {}
            Err(e) => return Err(format!("The reference {name} could not be read: {e}.")),
        }
    }
    Err(if name == "HEAD" {
        "The repository has no commits yet.".to_string()
    } else {
        format!("There is no branch or tag named {name} in the repository.")
    })
}

/// A non-file entry's kind as the refusal says it.
fn kind_text(kind: &str) -> &'static str {
    match kind {
        "symlink" => "a symlink",
        "submodule" => "a submodule",
        "executable" => "an executable file",
        _ => "not a directory",
    }
}

/// The overlay that turns the shipped `runtime-js/src` (`shipped`) into the commit's (`now`), both keyed by the path
/// from `runtime-js/` (`src/a.ts`). `manifest` is the installed base's file hashes, which every edited or deleted file
/// is tied to.
fn overlay_between(
    now: &BTreeMap<String, Entry>,
    shipped: &BTreeMap<String, Entry>,
    manifest: &BTreeMap<String, String>,
) -> Result<Overlay, String> {
    let base_hash = |path: &str| {
        manifest.get(path).cloned().ok_or_else(|| {
            format!("{JS_DIR}{path}: the installed source has no such file, so this change cannot be tied to it")
        })
    };
    let mut files = BTreeMap::new();
    for (path, entry) in now {
        if let Entry::Other { kind } = entry {
            return Err(format!(
                "{JS_DIR}{path} is {}; only regular files can be installed.",
                kind_text(kind)
            ));
        }
        if shipped.get(path) == Some(entry) {
            continue;
        }
        let Entry::File { bytes } = entry else {
            continue;
        };
        let change = match shipped.get(path) {
            None => OverlayEntry::New {
                bytes: bytes.clone(),
            },
            Some(_) => OverlayEntry::Edited {
                bytes: bytes.clone(),
                base_hash: base_hash(path)?,
            },
        };
        files.insert(path.clone(), change);
    }
    for (path, entry) in shipped {
        if !now.contains_key(path) && matches!(entry, Entry::File { .. }) {
            files.insert(
                path.clone(),
                OverlayEntry::Deleted {
                    base_hash: base_hash(path)?,
                },
            );
        }
    }
    Ok(Overlay { files })
}

/// The first line of a commit message, cut.
pub(crate) fn first_line(message: &[u8]) -> String {
    let line = message.lines().next().unwrap_or_default();
    let line = String::from_utf8_lossy(line);
    let line = line.trim();
    match line.char_indices().nth(MAX_MESSAGE_CHARS) {
        Some((at, _)) => format!("{} [\u{2026}]", &line[..at]),
        None => line.to_string(),
    }
}

/// Why [`commit_overlay`] did not give an overlay. Each caller words a git failure for its own flow.
#[derive(Debug)]
pub(crate) enum OverlayFailure {
    /// Reading the store failed; `shipped` says whether it was the shipped commit's files.
    Git { shipped: bool, error: GitError },
    /// The commit's `runtime-js/src` cannot be installed, in plain words.
    Refused(String),
}

/// The overlay that turns the shipped commit's `runtime-js/src` into `tip`'s, both read from Rust's `store`, and how many
/// files the two commits differ in outside `runtime-js/src`. `manifest` is the installed base's file hashes. A
/// non-directory in the place of `runtime-js/src`, or a non-file in it, is refused in plain words.
pub(crate) fn commit_overlay(
    store: &gix::Repository,
    shipped: ObjectId,
    tip: ObjectId,
    manifest: &BTreeMap<String, String>,
) -> Result<(Overlay, usize), OverlayFailure> {
    let git_err = |error| OverlayFailure::Git {
        shipped: false,
        error,
    };
    // `runtime-js/src` itself must be a directory: a symlink or file in its place is refused like any non-file.
    if let Some((path, kind)) = git::non_tree_on_path(store, tip, SRC_DIR).map_err(git_err)? {
        return Err(OverlayFailure::Refused(format!(
            "{path} is {}; only regular files can be installed.",
            kind_text(kind)
        )));
    }
    let src = |id: ObjectId| -> Result<BTreeMap<String, Entry>, GitError> {
        Ok(git::files_under(store, id, SRC_DIR)?
            .into_iter()
            .map(|(p, e)| (format!("src/{p}"), e))
            .collect())
    };
    let now = src(tip).map_err(git_err)?;
    let was = src(shipped).map_err(|error| OverlayFailure::Git {
        shipped: true,
        error,
    })?;
    let overlay = overlay_between(&now, &was, manifest).map_err(OverlayFailure::Refused)?;
    let outside_src = git::changed_files_outside(store, shipped, tip, SRC_DIR).map_err(git_err)?;
    Ok((overlay, outside_src))
}

/// Reads the commit `name` of the repository at `work` (`HEAD` when `None`) and makes the proposal of it against the
/// installed source `eff`. The steps, each refusing in plain words:
///
/// 1. open `work` isolated and resolve `name` to a commit id;
/// 2. the shipped commit must be that commit or one of its ancestors;
/// 3. the commits since it are imported into Rust's store (every object hashed again, size limits), and must be a
///    line of single-parent commits;
/// 4. the overlay is the store's `runtime-js/src` at the commit against the shipped commit's; the files that differ
///    anywhere else in the repository are only counted.
///
/// Nothing is written but the store's objects, and nothing is staged here.
pub(crate) fn propose_commit(
    root: &Path,
    work: &Path,
    name: Option<&str>,
    eff: &Effective,
) -> Result<ProposedCommit, String> {
    let base = &eff.manifest;
    let shipped = ObjectId::from_hex(base.repo_commit.as_bytes()).map_err(|_| {
        "PiDroid's installed source has no repository commit, so a commit cannot be checked against it.".to_string()
    })?;
    let repo = match git::open_isolated(work) {
        Ok(r) => r,
        Err(GitError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(no_repository());
        }
        Err(e) => return Err(read_failed(e)),
    };
    let tip = resolve_ref(&repo, name)?;
    // Ancestry is the commits' own parent links, which the hash of each commit fixes: the ref only said where to start.
    match git::is_ancestor(&repo, shipped, tip, MAX_COMMITS) {
        Ok(true) => {}
        Ok(false) | Err(GitError::NotFound) => {
            return Err(not_a_descendant(&repo, &base.repo_commit));
        }
        Err(e) => return Err(read_failed(e)),
    }
    let store = git::open_isolated(&store_dir(root)).map_err(|e| {
        log::error!(target: "pidroid::jsbuild", "opening the source store: {e}");
        "PiDroid's own copy of its source could not be opened. Restart PiDroid and propose again."
            .to_string()
    })?;
    git::import(&repo, &store, tip, shipped, ImportCaps::default()).map_err(read_failed)?;
    let chain = match git::first_parent_chain(&store, shipped, tip, MAX_COMMITS) {
        Ok(c) => c,
        Err(GitError::MergeCommit(id)) => {
            return Err(format!(
                "The commits since the installed version include a merge commit ({}). PiDroid reads only linear history: rebase onto the tag {} without merges and propose again.",
                short(&id.to_string()),
                base_tag(&base.repo_commit)
            ));
        }
        Err(GitError::NotFound) => return Err(not_a_descendant(&repo, &base.repo_commit)),
        Err(e) => return Err(read_failed(e)),
    };
    // Every commit is walked, not only the tip: an update carries each one over with a merge (see reconcile.rs), and a
    // commit whose change is too large to walk would fail there, after the user approved.
    let mut parent = shipped;
    for id in &chain {
        match git::changed_paths(&store, parent, *id) {
            Ok(_) => {}
            Err(GitError::TooLarge) => return Err(too_large_commit(&store, *id)),
            Err(e) => return Err(read_failed(e)),
        }
        parent = *id;
    }
    let mut messages = Vec::new();
    for id in chain.iter().rev().take(MAX_MESSAGES) {
        let commit = git::read_commit(&store, *id).map_err(read_failed)?;
        messages.push(first_line(&commit.message));
    }
    messages.reverse();
    let unlisted_commits = chain.len() - messages.len();
    let (overlay, outside_src) =
        commit_overlay(&store, shipped, tip, &base.files).map_err(|e| match e {
            OverlayFailure::Git {
                shipped: true,
                error: GitError::NotFound,
            } => "PiDroid's own copy of the installed source is missing. Restart PiDroid and propose again.".to_string(),
            OverlayFailure::Git { error, .. } => read_failed(error),
            OverlayFailure::Refused(why) => why,
        })?;
    if overlay.files == eff.overlay.files {
        return Err(NO_CHANGE.into());
    }
    overlay.validate(base).map_err(overlay_error)?;
    let digest = overlay.digest();
    Ok(ProposedCommit {
        overlay,
        digest,
        commit: tip.to_string(),
        messages,
        unlisted_commits,
        outside_src,
    })
}

/// The change of the user's that installing `proposed` would lose: the one running, or else the one still waiting to be
/// checked against an updated PiDroid. None when `proposed` descends from the commit that change was installed from, or
/// has each of its files as that change does, in its overlay or already in the base (`manifest`). An update's
/// carried-over commits are such a change, so a branch without them is caught here. Also returns the commit the
/// change was installed from.
pub(super) fn left_out(
    root: &Path,
    manifest: &BaseManifest,
    proposed: &ProposedCommit,
) -> Option<(LeftOut, String)> {
    let store = GenerationStore::peek(root)?;
    let (id, waiting) = match store.active_generation() {
        Some(id) => (id, false),
        None => (check_waiting(root)?, true),
    };
    let (overlay, meta) = store
        .read_generation(id)
        .map_err(|e| log::warn!(target: "pidroid::jsbuild", "reading generation {id}: {e}"))
        .ok()?;
    let built_on = || {
        let repo = git::open_isolated(&store_dir(root)).ok()?;
        let from = ObjectId::from_hex(meta.commit.as_bytes()).ok()?;
        let to = ObjectId::from_hex(proposed.commit.as_bytes()).ok()?;
        git::is_ancestor(&repo, from, to, MAX_COMMITS).ok()
    };
    // A path the proposal's overlay does not name has what the base has.
    let same = |path: &str, a: &OverlayEntry| match (a, proposed.overlay.files.get(path)) {
        (OverlayEntry::Deleted { .. }, Some(OverlayEntry::Deleted { .. })) => true,
        (OverlayEntry::Deleted { .. }, None) => !manifest.files.contains_key(path),
        (
            OverlayEntry::Edited { bytes: a, .. } | OverlayEntry::New { bytes: a },
            Some(OverlayEntry::Edited { bytes: b, .. } | OverlayEntry::New { bytes: b }),
        ) => a == b,
        (OverlayEntry::Edited { bytes, .. } | OverlayEntry::New { bytes }, None) => {
            manifest.files.get(path) == Some(&hex_sha256(bytes))
        }
        _ => false,
    };
    let kept = overlay.files.iter().all(|(path, entry)| same(path, entry));
    if kept || built_on() == Some(true) {
        return None;
    }
    let left = LeftOut {
        description: meta.description,
        waiting,
    };
    Some((left, meta.commit))
}

/// What the agent is told about a change its proposal leaves out: `{description, waiting, commit?}`. `commit` is there
/// only when the working copy at `work` has it, so that the agent can build on it.
fn left_out_report(work: &Path, left: &LeftOut, commit: &str) -> Value {
    let mut report = json!({"description": left.description, "waiting": left.waiting});
    let found = git::open_isolated(work).ok().is_some_and(|repo| {
        ObjectId::from_hex(commit.as_bytes())
            .ok()
            .is_some_and(|id| git::read_commit(&repo, id).is_ok())
    });
    if found {
        report["commit"] = json!(commit);
    }
    report
}

/// The current source: `src/` of the installed base with the active generation's overlay applied
/// (the base alone when there is none, or when the active overlay no longer applies, which is
/// logged), and the base's manifest. Also the active overlay, which a proposal is compared with.
pub(crate) struct Effective {
    pub tree: Tree,
    pub manifest: BaseManifest,
    pub overlay: Overlay,
    /// The active generation whose overlay is applied.
    pub generation: Option<u64>,
}

/// What the agent reads when the installed edits cannot be used.
fn unreadable_edits(why: &str) -> String {
    format!(
        "PiDroid cannot read the source changes already installed on this phone ({why}), so it cannot tell what your \
         edits would be made against. Nothing was changed; ask the user to check Settings, or try again."
    )
}

pub(crate) fn load_effective(root: &Path) -> Result<Effective, String> {
    let base = root.join("js").join("base");
    let manifest: BaseManifest = match std::fs::read(base.join("manifest.json")) {
        Ok(b) => serde_json::from_slice(&b)
            .map_err(|e| format!("the base manifest is unreadable: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("PiDroid's source is not installed on this phone yet".into());
        }
        Err(e) => return Err(format!("the base manifest is unreadable: {e}")),
    };
    let mut files = BTreeMap::new();
    read_src(&base.join("src"), "src", &mut files)
        .map_err(|e| format!("reading the source failed: {e}"))?;
    let base_tree = Tree { files };
    // An unreadable or inapplicable active generation is an error, never "the base": a proposal built on the base
    // would revert every installed edit.
    let active = match GenerationStore::peek(root) {
        None => None,
        Some(store) => store.read_active().map_err(|e| {
            log::warn!(target: "pidroid::jsbuild", "the active generation is unreadable: {e}");
            unreadable_edits("the active generation is unreadable")
        })?,
    };
    let (generation, overlay) = match active {
        Some((id, overlay, _)) => (Some(id), overlay),
        None => (None, Overlay::default()),
    };
    let tree = overlay.apply(&base_tree).map_err(|e| {
        log::warn!(target: "pidroid::jsbuild", "the active overlay does not apply to the base: {e}");
        unreadable_edits("they no longer match this version of PiDroid")
    })?;
    Ok(Effective {
        tree,
        manifest,
        overlay,
        generation,
    })
}

/// Reads every regular file under `dir` as `<prefix>/<relative path>`.
fn read_src(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!("{prefix}/{name}");
        let ft = entry.file_type()?;
        if ft.is_dir() {
            read_src(&entry.path(), &path, out)?;
        } else if ft.is_file() {
            out.insert(path, std::fs::read(entry.path())?);
        }
    }
    Ok(())
}

/// Arguments of `source_propose`; a wrong-typed `ext` or `call` counts as absent.
#[derive(Deserialize)]
struct ProposeArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
    #[serde(
        default,
        rename = "toolCallId",
        deserialize_with = "crate::host_args::lenient"
    )]
    tool_call_id: Option<String>,
    description: String,
    #[serde(default, rename = "ref")]
    reference: Option<String>,
}

fn parse<T: for<'de> Deserialize<'de>>(json: &str, name: &str) -> Result<T, String> {
    let v: Value =
        serde_json::from_str(json).map_err(|e| format!("BadHandle: bad {name} arguments: {e}"))?;
    crate::host_args::parse(&v).map_err(|e| format!("BadHandle: bad {name} arguments: {e}"))
}

fn proposer_only(ext: &Option<String>, what: &str) -> Result<(), String> {
    if ext.as_deref() == Some(PROPOSER) {
        Ok(())
    } else {
        Err(format!("BadHandle: only {PROPOSER} {what}"))
    }
}

/// The core's own attribution of the caller: the `ext` argument is only a claim, but the lease token
/// `call` names a tool call the approval gate recorded, with its tool name. Tool names of built-ins are
/// reserved (an installed extension cannot define `propose_source_change`), so a live lease of `tool` means the
/// call comes from this built-in's tool. No lease, an ended one or another tool's is refused.
fn tool_call_only(
    broker: &Broker,
    call: &Option<String>,
    tool: &str,
    what: &str,
) -> Result<(), String> {
    let leased = call.as_deref().and_then(|t| broker.lease_tool(t));
    check_leased(leased.as_deref(), tool, what)
}

fn check_leased(leased: Option<&str>, tool: &str, what: &str) -> Result<(), String> {
    if leased == Some(tool) {
        Ok(())
    } else {
        Err(format!(
            "BadHandle: only a running {tool} tool call of {PROPOSER} {what}"
        ))
    }
}

/// Host function `source_propose {ext, call, toolCallId?, description, ref?}` -> `{digest, commit, files, bytes, changes,
/// outside_src, smoke, leaves_out?}`: reads the commit `ref` (default `HEAD`) of the repository at [`WORKING_COPY`]
/// ([`propose_commit`]), stages the [`ProposedCommit`] in `proposals`, and then, as `ext_propose` does for an
/// extension's tests, **waits** for the candidate to be built and smoke tested in the sandbox ([`evaluate_candidate`]).
/// Only a candidate that passed gets a card in the Inbox; one that failed makes no card, and the agent gets
/// [`CandidateReport::failure_text`] as its tool error. `leaves_out` ([`left_out_report`]) is there when installing the
/// commit would lose a change of the user's, which the card warns about. Refused with [`NO_CHANGE`] when nothing differs from what runs.
/// Only [`PROPOSER`] may call it. It stages and shows a card and never installs: only the user's answer does, and a
/// later proposal replaces this one.
pub(crate) fn propose_host_fn(
    vfs: Arc<Vfs>,
    root: PathBuf,
    proposals: Arc<SourceProposals>,
    broker: Arc<Broker>,
    env: Arc<CandidateEnv>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, root, proposals, broker, env) = (
            vfs.clone(),
            root.clone(),
            proposals.clone(),
            broker.clone(),
            env.clone(),
        );
        async move {
            let p = {
                let (root, proposals) = (root.clone(), proposals.clone());
                blocking(move || prepare(&vfs, &root, &proposals, &broker, &json)).await?
            };
            let report =
                evaluate_candidate(&env, &p.staged, &p.store, &p.base_commit, &p.base).await;
            if let Some(why) = report.failure_text() {
                proposals.abandon(p.seq);
                return Err(format!(
                    "The change was not proposed to the user, because the candidate did not pass: {why}\nFix the code, commit it and propose again."
                ));
            }
            let mut built = card(
                &p.staged,
                &p.effective,
                &p.base,
                &report,
                &p.base_commit,
                &root,
            )
            .map_err(|e| {
                proposals.abandon(p.seq);
                format!("The change was not proposed to the user: {e}")
            })?;
            let smoke: Vec<Value> = report
                .smoke
                .iter()
                .map(|s| json!({"name": s.name, "ok": s.ok}))
                .collect();
            let (at, proposed) = (root.clone(), p.staged.proposed.clone());
            let manifest = p.manifest;
            let work = p.work;
            let lost = blocking(move || {
                Ok(left_out(&at, &manifest, &proposed).map(|(left, commit)| {
                    let report = left_out_report(&work, &left, &commit);
                    (left, report)
                }))
            })
            .await?;
            let mut out = p.summary;
            if let Some((left, report)) = lost {
                built.leaves_out = Some(left);
                out["leaves_out"] = report;
            }
            out["smoke"] = Value::Array(smoke);
            let at = root.clone();
            match proposals.publish(p.seq, built, report, |staged| is_current_on_disk(staged, &at))? {
                Published::Shown => Ok(out.to_string()),
                Published::Replaced => Err("A newer proposal replaced this one before its checks finished, so this one was not shown to the user. Propose again if you still want it.".into()),
                Published::Stale => Err("PiDroid's source changed before this change's checks finished, so it was not shown to the user. Propose it again.".into()),
            }
        }
    })
}

/// What [`prepare`] staged and what the evaluation and the card need.
struct Prepared {
    seq: u64,
    staged: StagedSource,
    store: GenerationStore,
    base_commit: String,
    /// The installed base's whole tree: the overlay applies to it.
    base: Tree,
    /// The source the user runs now, which the card diffs against.
    effective: Tree,
    /// The installed base's manifest.
    manifest: BaseManifest,
    /// `{digest, commit, files, bytes, changes, outside_src}`.
    summary: Value,
    /// The working copy the commit was read from.
    work: PathBuf,
}

fn prepare(
    vfs: &Vfs,
    root: &Path,
    proposals: &SourceProposals,
    broker: &Broker,
    json: &str,
) -> Result<Prepared, String> {
    let args: ProposeArgs = parse(json, "source_propose")?;
    proposer_only(&args.ext, "proposes source changes")?;
    tool_call_only(
        broker,
        &args.call,
        "propose_source_change",
        "proposes source changes",
    )?;
    let description = args.description.trim();
    if description.is_empty() {
        return Err("invalid: description: say what the change does and why".into());
    }
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(format!(
            "invalid: description: at most {MAX_DESCRIPTION_CHARS} characters"
        ));
    }
    let eff = load_effective(root)?;
    let work = vfs
        .resolve(WORKING_COPY, FsOp::Read, args.call.as_deref())
        .map_err(|e| e.message)?;
    let work = work.disk().map_err(|e| e.message)?;
    let set = propose_commit(root, work, args.reference.as_deref(), &eff)?;
    let bytes: usize = set
        .overlay
        .files
        .values()
        .map(|e| match e {
            OverlayEntry::Edited { bytes, .. } | OverlayEntry::New { bytes } => bytes.len(),
            OverlayEntry::Deleted { .. } => 0,
        })
        .sum();
    let changes: Vec<Value> = set
        .overlay
        .files
        .iter()
        .map(|(p, e)| {
            let kind = match e {
                OverlayEntry::Edited { .. } => "edited",
                OverlayEntry::New { .. } => "new",
                OverlayEntry::Deleted { .. } => "deleted",
            };
            json!({"path": p, "change": kind})
        })
        .collect();
    let summary = json!({"digest": set.digest12(), "commit": set.commit, "files": set.overlay.files.len(), "bytes": bytes, "changes": changes, "outside_src": set.outside_src});
    // The whole base, which the candidate is built from (the effective tree holds `src/` only).
    let base = BaseTree {
        dir: root.join("js").join("base"),
        manifest: eff.manifest.clone(),
    }
    .load_tree_verified()
    .map_err(|e| format!("reading the installed source failed: {e}"))?;
    let staged = StagedSource {
        id: new_id()?,
        origin: proposal_origin(broker, args.call.as_deref(), args.tool_call_id),
        description: description.to_string(),
        proposed: Arc::new(set),
        based_on: eff.generation,
        base_commit: eff.manifest.repo_commit.clone(),
    };
    let seq = proposals.stage(staged.clone())?;
    Ok(Prepared {
        seq,
        staged,
        store: GenerationStore::peek_or_empty(root),
        base_commit: eff.manifest.repo_commit.clone(),
        base,
        effective: eff.tree,
        summary,
        manifest: eff.manifest,
        work: work.to_path_buf(),
    })
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("invalid: source host call panicked: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsbuild::overlay::hex_sha256;

    fn tree(files: &[(&str, &str)]) -> Tree {
        Tree {
            files: files
                .iter()
                .map(|(p, b)| (p.to_string(), b.as_bytes().to_vec()))
                .collect(),
        }
    }

    fn manifest(t: &Tree) -> BaseManifest {
        BaseManifest {
            files: t
                .files
                .iter()
                .map(|(p, b)| (p.clone(), hex_sha256(b)))
                .collect(),
            build_commit: "c".into(),
            repo_commit: "c".into(),
            interface_version: 1,
            rolldown: "r".into(),
            quickjs: "q".into(),
        }
    }

    fn base() -> Tree {
        tree(&[
            ("src/a.ts", "a\n"),
            ("src/b.ts", "b\n"),
            ("build-config.json", "{}"),
        ])
    }

    fn staged_of(text: &str) -> StagedSource {
        let b = base();
        let m = manifest(&b);
        let mut overlay = Overlay::default();
        overlay.files.insert(
            "src/a.ts".into(),
            OverlayEntry::Edited {
                bytes: text.as_bytes().to_vec(),
                base_hash: m.files["src/a.ts"].clone(),
            },
        );
        StagedSource {
            id: new_id().unwrap(),
            origin: Origin::default(),
            description: "d".into(),
            proposed: Arc::new(ProposedCommit::for_test(overlay)),
            based_on: None,
            base_commit: "c".into(),
        }
    }

    /// Stages and publishes a card for `text`'s proposal; returns the ticket and the card's id.
    fn show(p: &SourceProposals, text: &str) -> (u64, String) {
        let s = staged_of(text);
        let b = base();
        let report = CandidateReport::for_test(&s, true, vec![]);
        let seq = p.stage(s.clone()).unwrap();
        let diffs = tempfile::tempdir().unwrap();
        let c = card(&s, &b, &b, &report, "c", diffs.path()).unwrap();
        let id = c.id.clone();
        assert_eq!(p.publish(seq, c, report, |_| true), Ok(Published::Shown));
        (seq, id)
    }

    #[test]
    fn a_new_proposal_replaces_the_pending_one_and_its_answer_is_refused() {
        let p = SourceProposals::default();
        let (_, old) = show(&p, "A\n");
        let changes = p.subscribe();
        let (_, new) = show(&p, "B\n");
        assert!(changes.has_changed().unwrap());
        assert_ne!(old, new);
        assert_eq!(p.card().unwrap().id, new);
        assert_eq!(
            p.answer(&old, true, |_| true),
            Err(AnswerError::NotWaiting),
            "an answer to the replaced card is refused"
        );
        // ...and the current card is untouched by it.
        assert_eq!(p.card().unwrap().id, new);
        // A proposal still being evaluated when a newer one is staged shows no card.
        let s = staged_of("C\n");
        let slow = p.stage(s.clone()).unwrap();
        p.stage(staged_of("D\n")).unwrap();
        let b = base();
        let report = CandidateReport::for_test(&s, true, vec![]);
        let diffs = tempfile::tempdir().unwrap();
        let c = card(&s, &b, &b, &report, "c", diffs.path()).unwrap();
        assert_eq!(
            p.publish(slow, c, report, |_| true),
            Ok(Published::Replaced)
        );
        assert!(p.card().is_none(), "staging cleared the old card");
    }

    #[test]
    fn a_card_for_source_that_no_longer_runs_is_not_shown() {
        let p = SourceProposals::default();
        let s = staged_of("A\n");
        let b = base();
        let report = CandidateReport::for_test(&s, true, vec![]);
        let seq = p.stage(s.clone()).unwrap();
        let diffs = tempfile::tempdir().unwrap();
        let c = card(&s, &b, &b, &report, "c", diffs.path()).unwrap();
        assert_eq!(p.publish(seq, c, report, |_| false), Ok(Published::Stale));
        assert!(p.card().is_none() && p.current().is_none());
    }

    #[test]
    fn staging_is_refused_while_an_approval_waits() {
        let p = SourceProposals::default();
        let (_, id) = show(&p, "A\n");
        assert_eq!(p.answer(&id, true, |_| true), Ok(()));
        let e = p.stage(staged_of("B\n")).unwrap_err();
        assert_eq!(e, APPROVAL_WAITING);
        // The approval is intact, and once taken a new proposal is accepted.
        let a = p.take_approved().expect("the approval survived");
        assert_eq!(a.staged.description, "d");
        // Refused until the install has ended: the stored approval stays until then.
        assert_eq!(p.stage(staged_of("B\n")).unwrap_err(), APPROVAL_WAITING);
        p.finish_approved(&a.id);
        assert!(p.stage(staged_of("B\n")).is_ok());
    }

    #[test]
    fn install_is_checked_again_and_answers_are_single() {
        let p = SourceProposals::default();
        // Current: recorded, the card leaves, an answer again is refused.
        let (_, id) = show(&p, "A\n");
        assert_eq!(p.answer(&id, true, |_| true), Ok(()));
        assert!(p.card().is_none());
        assert_eq!(p.answer(&id, true, |_| true), Err(AnswerError::NotWaiting));
        let taken = p.take_approved().expect("approved");
        assert!(p.take_approved().is_none());
        p.finish_approved(&taken.id);
        // Stale at answer time: refused with plain text, the card is dropped, nothing is approved.
        let (_, id) = show(&p, "B\n");
        let e = p.answer(&id, true, |_| false).unwrap_err();
        assert_eq!(e, AnswerError::Stale);
        assert!(e.to_string().contains("propose it again"));
        assert!(p.card().is_none() && p.take_approved().is_none() && p.current().is_none());
        // Reject drops it without asking whether it is current.
        let (_, id) = show(&p, "C\n");
        assert_eq!(p.answer(&id, false, |_| panic!("not asked")), Ok(()));
        assert!(p.card().is_none() && p.take_approved().is_none());
        // A failed candidate's ticket drops the proposal, unless a newer one replaced it.
        let seq = p.stage(staged_of("E\n")).unwrap();
        p.abandon(seq);
        assert!(p.current().is_none());
        let old = p.stage(staged_of("F\n")).unwrap();
        p.stage(staged_of("G\n")).unwrap();
        p.abandon(old);
        assert!(p.current().is_some());
    }

    /// `<root>/js/base` for tree `t` (manifest and `src/` files).
    fn install_base_dir(root: &Path, t: &Tree) -> BaseManifest {
        // The store first: it writes the js directory's version file, which a directory with content lacks.
        GenerationStore::open(root).unwrap();
        let m = manifest(t);
        let base = root.join("js/base");
        for (p, b) in t.files.iter().filter(|(p, _)| p.starts_with("src/")) {
            std::fs::create_dir_all(base.join(p).parent().unwrap()).unwrap();
            std::fs::write(base.join(p), b).unwrap();
        }
        std::fs::write(base.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
        m
    }

    fn gen_meta() -> super::super::generations::GenMeta {
        super::super::generations::GenMeta {
            base_commit: "c".into(),
            commit: "c".into(),
            interface: 1,
            created_ms: 1,
            smoke: super::super::generations::SmokeResults { results: vec![] },
            snapshot_digest: "d".into(),
            description: "d".into(),
            changes: Vec::new(),
        }
    }

    fn install_gen(root: &Path, m: &BaseManifest, text: &str) -> u64 {
        let mut o = Overlay::default();
        o.files.insert(
            "src/a.ts".into(),
            OverlayEntry::Edited {
                bytes: text.as_bytes().to_vec(),
                base_hash: m.files["src/a.ts"].clone(),
            },
        );
        GenerationStore::open(root)
            .unwrap()
            .install(&o, gen_meta())
            .unwrap()
    }

    #[test]
    fn staged_source_records_the_generation_it_was_built_on() {
        let root = tempfile::tempdir().unwrap();
        let b = base();
        let m = install_base_dir(root.path(), &b);
        // No generation: built on the base alone.
        let eff = load_effective(root.path()).unwrap();
        assert_eq!(eff.generation, None);
        let id = install_gen(root.path(), &m, "A1\n");
        let eff = load_effective(root.path()).unwrap();
        assert_eq!(eff.generation, Some(id));
        assert_eq!(eff.tree.files["src/a.ts"], b"A1\n");
        assert!(eff.overlay.files.contains_key("src/a.ts"));
        let staged = StagedSource {
            id: String::new(),
            origin: Origin::default(),
            description: "d".into(),
            proposed: Arc::new(ProposedCommit::for_test(eff.overlay.clone())),
            based_on: eff.generation,
            base_commit: eff.manifest.repo_commit.clone(),
        };
        let store = GenerationStore::open(root.path()).unwrap();
        assert!(staged.is_current(&store, "c"));
        assert!(!staged.is_current(&store, "other-build"));
        // Another install, or going back to the base, makes it stale.
        let id2 = install_gen(root.path(), &m, "A2\n");
        assert_ne!(id, id2);
        assert!(!staged.is_current(&store, "c"));
        store.activate(Some(id)).unwrap();
        assert!(staged.is_current(&store, "c"));
        store.activate(None).unwrap();
        assert!(!staged.is_current(&store, "c"));
    }

    #[test]
    fn an_unreadable_active_generation_is_an_error_not_the_base() {
        let root = tempfile::tempdir().unwrap();
        let b = base();
        let m = install_base_dir(root.path(), &b);
        let id = install_gen(root.path(), &m, "A1\n");
        std::fs::write(
            root.path().join(format!("js/overlay/{id}/index.json")),
            "not json",
        )
        .unwrap();
        let e = load_effective(root.path()).err().unwrap();
        assert!(
            e.contains("cannot read the source changes already installed"),
            "{e}"
        );
        let vfs_free = |r: Result<Effective, String>| r.err().unwrap();
        assert!(vfs_free(load_effective(root.path())).contains("Nothing was changed"));
        // An overlay that no longer applies to the base is refused the same way.
        let root2 = tempfile::tempdir().unwrap();
        let m2 = install_base_dir(root2.path(), &b);
        install_gen(root2.path(), &m2, "A1\n");
        std::fs::write(root2.path().join("js/base/src/a.ts"), "base changed\n").unwrap();
        let e = load_effective(root2.path()).err().unwrap();
        assert!(e.contains("no longer match this version of PiDroid"), "{e}");
    }

    #[test]
    fn only_a_running_tool_call_of_the_built_in_may_call_the_host_fn() {
        // The `ext` argument is a claim; the gate's record of the lease token's tool is the attribution.
        assert!(check_leased(Some("propose_source_change"), "propose_source_change", "x").is_ok());
        for leased in [None, Some("write"), Some("git"), Some("")] {
            let e = check_leased(leased, "propose_source_change", "proposes source changes")
                .unwrap_err();
            assert_eq!(
                e,
                "BadHandle: only a running propose_source_change tool call of source-edit proposes source changes"
            );
        }
    }

    #[test]
    fn only_source_edit_may_call_the_host_fn() {
        let args: ProposeArgs = parse(
            r#"{"ext":"source-edit","description":"d","ref":"main"}"#,
            "source_propose",
        )
        .unwrap();
        assert!(proposer_only(&args.ext, "x").is_ok());
        assert_eq!(args.reference.as_deref(), Some("main"));
        for json in [
            r#"{"ext":"extension-install","description":"d"}"#,
            r#"{"description":"d"}"#,
            r#"{"ext":5,"description":"d"}"#,
        ] {
            let a: ProposeArgs = parse(json, "source_propose").unwrap();
            assert_eq!(a.reference, None);
            let e = proposer_only(&a.ext, "proposes source changes").unwrap_err();
            assert_eq!(
                e, "BadHandle: only source-edit proposes source changes",
                "{json}"
            );
        }
        let e = parse::<ProposeArgs>("not json", "source_propose")
            .err()
            .unwrap();
        assert!(e.starts_with("BadHandle: bad source_propose arguments"));
    }

    fn file(text: &str) -> Entry {
        Entry::File {
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn entries(files: &[(&str, Entry)]) -> BTreeMap<String, Entry> {
        files
            .iter()
            .map(|(p, e)| (p.to_string(), e.clone()))
            .collect()
    }

    fn hashes(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        files
            .iter()
            .map(|(p, b)| (p.to_string(), hex_sha256(b.as_bytes())))
            .collect()
    }

    #[test]
    fn the_overlay_is_the_difference_of_the_two_trees() {
        let was = entries(&[
            ("src/a.ts", file("a\n")),
            ("src/b.ts", file("b\n")),
            ("src/c.ts", file("c\n")),
        ]);
        let now = entries(&[
            ("src/a.ts", file("A\n")),
            ("src/c.ts", file("c\n")),
            ("src/d.ts", file("d\n")),
        ]);
        let manifest = hashes(&[
            ("src/a.ts", "a\n"),
            ("src/b.ts", "b\n"),
            ("src/c.ts", "c\n"),
        ]);
        let o = overlay_between(&now, &was, &manifest).unwrap();
        assert_eq!(
            o.files.keys().collect::<Vec<_>>(),
            vec!["src/a.ts", "src/b.ts", "src/d.ts"]
        );
        assert_eq!(
            o.files["src/a.ts"],
            OverlayEntry::Edited {
                bytes: b"A\n".to_vec(),
                base_hash: hex_sha256(b"a\n")
            }
        );
        assert_eq!(
            o.files["src/b.ts"],
            OverlayEntry::Deleted {
                base_hash: hex_sha256(b"b\n")
            }
        );
        assert!(matches!(o.files["src/d.ts"], OverlayEntry::New { .. }));
        // The same trees: no overlay.
        assert!(overlay_between(&was, &was, &manifest)
            .unwrap()
            .files
            .is_empty());
    }

    #[test]
    fn only_regular_files_under_src_are_installed() {
        let manifest = hashes(&[("src/a.ts", "a\n")]);
        let was = entries(&[("src/a.ts", file("a\n"))]);
        for (kind, text) in [
            ("symlink", "a symlink"),
            ("submodule", "a submodule"),
            ("executable", "an executable file"),
        ] {
            let now = entries(&[
                ("src/a.ts", file("a\n")),
                ("src/x.ts", Entry::Other { kind }),
            ]);
            let e = overlay_between(&now, &was, &manifest).unwrap_err();
            assert_eq!(
                e,
                format!("runtime-js/src/x.ts is {text}; only regular files can be installed.")
            );
        }
        // A change the installed base cannot vouch for is refused.
        let now = entries(&[("src/a.ts", file("A\n"))]);
        let e = overlay_between(&now, &was, &BTreeMap::new()).unwrap_err();
        assert!(e.contains("cannot be tied to it"), "{e}");
    }

    #[test]
    fn a_ref_is_a_branch_a_tag_head_or_a_commit_id_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let repo = gix::init_bare(dir.path()).unwrap();
        for bad in [
            "HEAD~1",
            "HEAD^",
            "main..dev",
            "a b",
            "-x",
            "/x",
            "x/",
            "@{u}",
            "main:src",
            "..",
            "x.lock",
            "a//b",
            "refs/heads/../x",
            "HEAD@{1}",
            "main~2",
        ] {
            let e = resolve_ref(&repo, Some(bad)).unwrap_err();
            assert!(
                e.contains("is not a branch, a tag, HEAD or a 40-digit commit id"),
                "{bad}: {e}"
            );
        }
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(resolve_ref(&repo, Some(id)).unwrap().to_string(), id);
        assert_eq!(
            resolve_ref(&repo, Some(&id.to_uppercase()))
                .unwrap()
                .to_string(),
            id
        );
        // A good name the repository lacks, and a repository with no commit.
        assert_eq!(
            resolve_ref(&repo, Some("feature/x")).unwrap_err(),
            "There is no branch or tag named feature/x in the repository."
        );
        assert_eq!(
            resolve_ref(&repo, None).unwrap_err(),
            "The repository has no commits yet."
        );
    }

    #[test]
    fn a_cut_commit_message_line_says_so() {
        let kept = "m".repeat(MAX_MESSAGE_CHARS);
        assert_eq!(first_line(format!(" {kept} \nbody").as_bytes()), kept);
        assert_eq!(
            first_line(format!("{kept}x").as_bytes()),
            format!("{kept} [\u{2026}]")
        );
    }
}
