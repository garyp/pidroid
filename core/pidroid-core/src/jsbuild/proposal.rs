//! The agent's two source-editing host functions: `source_edit` copies a file
//! of the effective source (the base with the active generation's overlay applied) into the
//! agent's drafts directory `/workspace/src-drafts`, and `source_propose` snapshots the drafts
//! into an [`Overlay`] ([`snapshot_drafts`]) and stages it. Only the `source-edit` built-in may
//! call them (`BadHandle` otherwise), as only `extension-install` calls `ext_propose`
//! ([`crate::ext::proposal`]).
//!
//! The drafts are the agent's and untrusted. [`snapshot_drafts`] reads them once, within the
//! overlay's caps ([`Overlay::validate`] plus the walk's own), and pins the result with a digest:
//! the candidate build, the approval card and the install all use that [`DraftSet`], never the live
//! drafts, so an edit after the snapshot changes nothing.
//!
//! Layout: a draft of `src/agent.ts` is `/workspace/src-drafts/src/agent.ts`, so a draft's path
//! under the drafts directory is its path in the tree. Only the directory the effective tree has
//! (`src/`) can be edited. A file is deleted by an empty file `<path>.deleted` (and no draft of
//! `<path>` beside it).
//!
//! The effective tree is read from disk per call (`<data>/js/base` plus the active generation,
//! read-only through [`GenerationStore::peek`]), so these functions need no handle on the running
//! build: [`super::install`] boots from a generation, and these read the same two places.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pidroid_bundle::Tree;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use super::candidate::{evaluate_candidate, CandidateEnv, CandidateReport};
use super::card::{card, SourceCard};
use super::generations::GenerationStore;
use super::overlay::{
    check_path, hex_sha256, Overlay, OverlayEntry, OverlayError, MAX_FILES, MAX_FILE_BYTES,
    MAX_TOTAL_BYTES,
};
use super::source::{BaseManifest, BaseTree};
use crate::broker::capability::FsOp;
use crate::broker::Broker;
use crate::ext::snapshot::{check_path_within, read_with, ReadError, Rules};
use crate::runtime::{json_host_fn, HostFn};
use crate::vfs::Vfs;

/// The built-in allowed to call `source_edit` and `source_propose`.
pub const PROPOSER: &str = "source-edit";
/// Where the agent drafts its edits.
pub const DRAFTS: &str = "/workspace/src-drafts";
/// The suffix of an empty file that marks `<path>` for deletion.
pub const DELETED_SUFFIX: &str = ".deleted";
/// `base_hash` of a draft of a file the base does not have.
pub const NEW_FILE: &str = "new";
/// Longest proposal description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 300;
/// What `source_propose` says when the drafts equal the current source.
pub const NO_CHANGE: &str = "no draft differs from the current source";
/// Most path segments of a draft, `src/` included (the tree's deepest file is 4).
const MAX_DEPTH: usize = 8;

/// What the drafts directory may hold: the overlay's caps, text only.
const DRAFT_RULES: Rules = Rules {
    max_files: MAX_FILES,
    max_file_bytes: MAX_FILE_BYTES as u64,
    max_total_bytes: MAX_TOTAL_BYTES as u64,
    max_depth: MAX_DEPTH,
    file_types: None,
    utf8_only: true,
};

/// The drafts as one pinned value: `overlay` is the whole overlay the candidate would install
/// (the active generation's edits carried over, then the drafts' changes), and `digest` is
/// [`Overlay::digest`] of it, taken once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftSet {
    pub overlay: Overlay,
    pub digest: [u8; 32],
}

impl DraftSet {
    /// The digest's first 12 hex digits, as the cards show it.
    pub fn digest12(&self) -> String {
        self.digest
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

/// One source proposal, snapshotted and waiting for the build and the user.
#[derive(Clone, Debug)]
pub struct StagedSource {
    pub description: String,
    pub drafts: Arc<DraftSet>,
    /// The active generation the overlay was built on top of (`None`: the base alone). The overlay
    /// carries that generation's edits, so it is only right while the same one is active.
    pub based_on: Option<u64>,
    /// The base the snapshot was made against (`BaseManifest::build_commit`).
    pub base_commit: String,
}

impl StagedSource {
    /// Whether the snapshot still matches what is installed: the same generation is active and the
    /// base is the same build. The candidate build asks before building and the install again before installing.
    pub fn is_current(&self, store: &GenerationStore, base_commit: &str) -> bool {
        self.based_on == store.active_generation() && self.base_commit == base_commit
    }
}

/// What the user is asked: the card, and what Install would install ([`super::install`]).
#[derive(Clone, Debug)]
pub struct Pending {
    pub card: Arc<SourceCard>,
    pub staged: StagedSource,
    /// The passed candidate (its bundle is what Install caches).
    pub report: CandidateReport,
}

/// A proposal the user answered Install to, waiting for [`super::install::install_snapshot`].
#[derive(Clone, Debug)]
pub struct Approved {
    /// The card's id: what the install is asked for.
    pub id: String,
    pub staged: StagedSource,
    pub report: CandidateReport,
}

/// What `source_propose` says while the user's approval of an earlier change waits to be installed.
pub const APPROVAL_WAITING: &str = "An earlier change was approved by the user and is waiting to be installed (it installs when the agent is idle), so no new change can be proposed yet. Wait for it to be installed, then read the files again with edit_source and propose again.";

/// Why [`SourceProposals::answer`] did not record the answer. The text is the user's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AnswerError {
    #[error("That change is no longer waiting for an answer.")]
    NotWaiting,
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
}

/// The staged source proposal, its card and the user's answer. One at a time, in memory only (a restart clears it): a
/// new proposal replaces the old one, whose card goes and whose answer is then refused.
pub struct SourceProposals {
    slot: Mutex<Slot>,
    changes: watch::Sender<u64>,
}

impl Default for SourceProposals {
    fn default() -> Self {
        Self {
            slot: Mutex::new(Slot::default()),
            changes: watch::Sender::new(0),
        }
    }
}

impl SourceProposals {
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

    /// Stages `s`, replacing everything of an earlier proposal (its card, its answer). Returns the ticket
    /// [`Self::publish`] and [`Self::abandon`] take.
    ///
    /// Refused while an approved change waits for its install ([`Self::take_approved`]): the user's approval is
    /// never dropped by a later proposal, so the agent waits for the install first.
    pub fn stage(&self, s: StagedSource) -> Result<u64, String> {
        let mut slot = self.lock();
        if slot.approved.is_some() {
            return Err(APPROVAL_WAITING.into());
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

    /// Shows `card` for the proposal of ticket `seq`, which passed with `report`. `false` when a newer proposal
    /// replaced it meanwhile: nothing is shown then.
    pub fn publish(&self, seq: u64, card: SourceCard, report: CandidateReport) -> bool {
        let mut slot = self.lock();
        let Some(staged) = slot.staged.clone().filter(|_| slot.seq == seq) else {
            return false;
        };
        slot.pending = Some(Pending {
            card: Arc::new(card),
            staged,
            report,
        });
        drop(slot);
        self.changed();
        true
    }

    /// Drops proposal `seq` (its candidate failed), unless a newer one replaced it.
    pub fn abandon(&self, seq: u64) {
        let mut slot = self.lock();
        if slot.seq == seq {
            slot.staged = None;
            slot.pending = None;
            drop(slot);
            self.changed();
        }
    }

    /// The card the Inbox shows, if one waits.
    pub fn card(&self) -> Option<Arc<SourceCard>> {
        self.lock().pending.as_ref().map(|p| p.card.clone())
    }

    /// The card id of the approved proposal that waits for its install, if one does.
    pub fn approved_id(&self) -> Option<String> {
        self.lock().approved.as_ref().map(|a| a.id.clone())
    }

    /// The proposal the user approved and nothing installed yet. Every install attempt takes it, whether it then
    /// succeeds or fails: while it stays, [`Self::stage`] refuses every new proposal.
    pub fn take_approved(&self) -> Option<Approved> {
        let taken = self.lock().approved.take();
        if taken.is_some() {
            self.changed();
        }
        taken
    }

    /// Records the user's answer to the card `id`. Reject drops the proposal. Install checks, once more, that the
    /// installed source is still what the proposal was made on (`current`): when it is not, the proposal is dropped
    /// and the answer refused. Either way the card leaves the Inbox. An `id` that is not the pending card's (an
    /// answered, replaced or restarted-away one) is refused and changes nothing.
    pub fn answer(
        &self,
        id: &str,
        install: bool,
        current: impl FnOnce(&StagedSource) -> bool,
    ) -> Result<(), AnswerError> {
        let mut slot = self.lock();
        if slot.pending.as_ref().map(|p| p.card.id.as_str()) != Some(id) {
            return Err(AnswerError::NotWaiting);
        }
        let p = slot.pending.take().expect("checked above");
        slot.staged = None;
        let out = if install && !current(&p.staged) {
            Err(AnswerError::Stale)
        } else {
            if install {
                slot.approved = Some(Approved {
                    id: p.card.id.clone(),
                    staged: p.staged,
                    report: p.report,
                });
            }
            Ok(())
        };
        drop(slot);
        self.changed();
        out
    }
}

/// Whether `staged` still matches what is installed under `root` ([`StagedSource::is_current`]): read from disk, as
/// [`load_effective`] does.
pub(crate) fn is_current_on_disk(staged: &StagedSource, root: &Path) -> bool {
    let commit = std::fs::read(root.join("js").join("base").join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<BaseManifest>(&b).ok())
        .map(|m| m.build_commit);
    match commit {
        Some(c) => staged.is_current(&GenerationStore::peek_or_empty(root), &c),
        None => false,
    }
}

/// The overlay's refusal as the agent reads it. A bad path says what a good one is.
fn overlay_error(e: OverlayError) -> String {
    match e {
        OverlayError::BadPath(p) => format!(
            "unsafe or unsupported path: {p}. A source file is under src/ and ends in .ts, .d.ts, .js, .mjs, .json, .md or .txt"
        ),
        e => e.to_string(),
    }
}

/// The overlay the effective tree already is, against the base: what a candidate must keep.
/// Only `src/` is editable, so only `src/` is read.
fn carried(effective: &Tree, base: &BaseManifest) -> BTreeMap<String, OverlayEntry> {
    let mut out = BTreeMap::new();
    for (path, bytes) in effective
        .files
        .iter()
        .filter(|(p, _)| p.starts_with("src/"))
    {
        match base.files.get(path) {
            None => {
                out.insert(
                    path.clone(),
                    OverlayEntry::New {
                        bytes: bytes.clone(),
                    },
                );
            }
            Some(h) if *h != hex_sha256(bytes) => {
                out.insert(
                    path.clone(),
                    OverlayEntry::Edited {
                        bytes: bytes.clone(),
                        base_hash: h.clone(),
                    },
                );
            }
            Some(_) => {}
        }
    }
    for (path, h) in base.files.iter().filter(|(p, _)| p.starts_with("src/")) {
        if !effective.files.contains_key(path) {
            out.insert(
                path.clone(),
                OverlayEntry::Deleted {
                    base_hash: h.clone(),
                },
            );
        }
    }
    out
}

/// Reads the drafts directory once and turns it into a [`DraftSet`] against `effective` (the
/// current source) and `base` (the installed base's manifest). Authorizes reading
/// `/workspace/src-drafts` as [`snapshot_drafts_for`] does for a tool call, without one.
pub fn snapshot_drafts(
    vfs: &Vfs,
    effective: &Tree,
    base: &BaseManifest,
) -> Result<DraftSet, String> {
    snapshot_drafts_for(vfs, None, effective, base)
}

/// [`snapshot_drafts`] for tool call `call` (its lease counts toward the read).
pub(crate) fn snapshot_drafts_for(
    vfs: &Vfs,
    call: Option<&str>,
    effective: &Tree,
    base: &BaseManifest,
) -> Result<DraftSet, String> {
    let resolved = vfs
        .resolve(DRAFTS, FsOp::Read, call)
        .map_err(|e| e.message)?;
    let disk = resolved.disk().map_err(|e| e.message)?;
    snapshot_dir(disk, effective, base)
}

/// [`snapshot_drafts`] over the directory itself.
pub(crate) fn snapshot_dir(
    dir: &Path,
    effective: &Tree,
    base: &BaseManifest,
) -> Result<DraftSet, String> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {}
        _ => return Err(NO_CHANGE.into()),
    }
    let drafts = read_with(dir, &DRAFT_RULES).map_err(|e| match e {
        ReadError::Rules(m) | ReadError::Io(m) => format!("{DRAFTS}: {m}"),
    })?;
    let mut entries = carried(effective, base);
    let mut changed = false;
    for (rel, bytes) in &drafts.files {
        if let Some(target) = rel.strip_suffix(DELETED_SUFFIX) {
            check_path(target).map_err(overlay_error)?;
            if !bytes.is_empty() {
                return Err(format!("{rel}: a deletion marker must be an empty file"));
            }
            if drafts.files.contains_key(target) {
                return Err(format!(
                    "{target}: has a draft and a {DELETED_SUFFIX} marker; keep one"
                ));
            }
            if !effective.files.contains_key(target) {
                return Err(format!(
                    "{target}: cannot be deleted, it is not a file of the current source"
                ));
            }
            changed = true;
            match base.files.get(target) {
                Some(h) => {
                    entries.insert(
                        target.to_string(),
                        OverlayEntry::Deleted {
                            base_hash: h.clone(),
                        },
                    );
                }
                // An overlay's own new file: dropping its entry deletes it.
                None => {
                    entries.remove(target);
                }
            }
            continue;
        }
        check_path(rel).map_err(overlay_error)?;
        if effective.files.get(rel) == Some(bytes) {
            continue;
        }
        changed = true;
        match base.files.get(rel) {
            Some(h) if *h == hex_sha256(bytes) => {
                // Back to the base's content: no entry.
                entries.remove(rel);
            }
            Some(h) => {
                entries.insert(
                    rel.clone(),
                    OverlayEntry::Edited {
                        bytes: bytes.clone(),
                        base_hash: h.clone(),
                    },
                );
            }
            None => {
                entries.insert(
                    rel.clone(),
                    OverlayEntry::New {
                        bytes: bytes.clone(),
                    },
                );
            }
        }
    }
    if !changed {
        return Err(NO_CHANGE.into());
    }
    let overlay = Overlay { files: entries };
    overlay.validate(base).map_err(overlay_error)?;
    let digest = overlay.digest();
    Ok(DraftSet { overlay, digest })
}

/// The current source: `src/` of the installed base with the active generation's overlay applied
/// (the base alone when there is none, or when the active overlay no longer applies, which is
/// logged), and the base's manifest. Also the active overlay, for [`edit`]'s `from`.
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

/// Arguments of `source_edit`; a wrong-typed `ext` or `call` counts as absent.
#[derive(Deserialize)]
struct EditArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
    path: String,
    #[serde(default)]
    replace: bool,
}

/// Arguments of `source_propose`.
#[derive(Deserialize)]
struct ProposeArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
    description: String,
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
/// reserved (an installed extension cannot define `edit_source`), so a live lease of `tool` means the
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

/// Host function `source_edit {ext, call, path, replace?}` -> `{draft, base_hash, from}`: copies
/// the current source's `path` (a tree path under `src/`) to `/workspace/src-drafts/<path>`.
/// `from` is `"overlay"` when the active generation changed the file, else `"base"`; a path the
/// source does not have gets an empty draft, `from: "new"`, `base_hash: "new"`. `base_hash` is the
/// base file's SHA-256, which the overlay's entry is tied to. A draft that exists is kept unless
/// `replace`. Only [`PROPOSER`] may call it. The write is authorized for tool call `call`.
pub(crate) fn edit_host_fn(vfs: Arc<Vfs>, root: PathBuf, broker: Arc<Broker>) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, root, broker) = (vfs.clone(), root.clone(), broker.clone());
        async move { blocking(move || edit(&vfs, &root, &broker, &json).map(|v| v.to_string())).await }
    })
}

fn edit(vfs: &Vfs, root: &Path, broker: &Broker, json: &str) -> Result<Value, String> {
    let args: EditArgs = parse(json, "source_edit")?;
    proposer_only(&args.ext, "edits source")?;
    tool_call_only(broker, &args.call, "edit_source", "edits source")?;
    let path = args.path.as_str();
    check_path(path).map_err(overlay_error)?;
    check_path_within(path, MAX_DEPTH).map_err(|m| format!("invalid: {m}"))?;
    if path.ends_with(DELETED_SUFFIX) {
        return Err(format!(
            "invalid: {path}: a {DELETED_SUFFIX} file is a deletion marker, not a source file"
        ));
    }
    let draft = format!("{DRAFTS}/{path}");
    let resolved = vfs
        .resolve(&draft, FsOp::Write, args.call.as_deref())
        .map_err(|e| e.message)?;
    let disk = resolved.disk().map_err(|e| e.message)?.to_path_buf();
    let eff = load_effective(root)?;
    let io = |e: std::io::Error| format!("{draft}: {e}");
    match std::fs::symlink_metadata(&disk) {
        Ok(_) if !args.replace => {
            return Err(format!(
                "{draft} already exists; edit it, or pass replace: true to start over from the current source"
            ));
        }
        Ok(m) if !m.is_file() => return Err(format!("{draft} is not a file")),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let (bytes, from) = match eff.tree.files.get(path) {
        Some(b) if eff.overlay.files.contains_key(path) => (b.clone(), "overlay"),
        Some(b) => (b.clone(), "base"),
        None => (Vec::new(), "new"),
    };
    let base_hash = eff
        .manifest
        .files
        .get(path)
        .cloned()
        .unwrap_or_else(|| NEW_FILE.to_string());
    if let Some(parent) = disk.parent() {
        std::fs::create_dir_all(parent).map_err(io)?;
    }
    // Beside the destination under a hidden name, then renamed: a draft is never half written.
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).map_err(|e| format!("random: {e}"))?;
    let tmp = disk.with_file_name(format!(".edit-{}", crate::ext::store::hex(&id)));
    let placed = std::fs::write(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &disk));
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(e));
    }
    Ok(json!({"draft": draft, "base_hash": base_hash, "from": from}))
}

/// Host function `source_propose {ext, call, description}` -> `{digest, files, bytes, changes, smoke, shown}`: snapshots the
/// drafts against the current source ([`snapshot_drafts`]), stages the [`DraftSet`] in `proposals`, and then, as
/// `ext_propose` does for an extension's tests, **waits** for the candidate to be built and smoke tested in the sandbox
/// ([`evaluate_candidate`]). Only a candidate that passed gets a card in the Inbox; one that failed makes no card, and
/// the agent gets [`CandidateReport::failure_text`] as its tool error. Refused with [`NO_CHANGE`] when nothing differs.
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
                    "The change was not proposed to the user, because the candidate did not pass: {why}\nFix the drafts and propose again."
                ));
            }
            let built =
                card(&p.staged, &p.effective, &p.base, &report, &p.base_commit).map_err(|e| {
                    proposals.abandon(p.seq);
                    format!("The change was not proposed to the user: {e}")
                })?;
            let smoke: Vec<Value> = report
                .smoke
                .iter()
                .map(|s| json!({"name": s.name, "ok": s.ok}))
                .collect();
            let mut out = p.summary;
            out["smoke"] = Value::Array(smoke);
            if !proposals.publish(p.seq, built, report) {
                return Err("A newer proposal replaced this one before its checks finished, so this one was not shown to the user. Propose again if you still want it.".into());
            }
            Ok(out.to_string())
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
    /// `{digest, files, bytes, changes}`.
    summary: Value,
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
    let set = snapshot_drafts_for(vfs, args.call.as_deref(), &eff.tree, &eff.manifest)?;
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
    let summary = json!({"digest": set.digest12(), "files": set.overlay.files.len(), "bytes": bytes, "changes": changes});
    // The whole base, which the candidate is built from (the effective tree holds `src/` only).
    let base = BaseTree {
        dir: root.join("js").join("base"),
        manifest: eff.manifest.clone(),
    }
    .load_tree_verified()
    .map_err(|e| format!("reading the installed source failed: {e}"))?;
    let staged = StagedSource {
        description: description.to_string(),
        drafts: Arc::new(set),
        based_on: eff.generation,
        base_commit: eff.manifest.build_commit.clone(),
    };
    let seq = proposals.stage(staged.clone())?;
    Ok(Prepared {
        seq,
        staged,
        store: GenerationStore::peek_or_empty(root),
        base_commit: eff.manifest.build_commit,
        base,
        effective: eff.tree,
        summary,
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
            repo_commit: String::new(),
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

    fn drafts(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (p, b) in files {
            let f = d.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b).unwrap();
        }
        d
    }

    fn staged_of(text: &str) -> StagedSource {
        let b = base();
        let m = manifest(&b);
        let d = drafts(&[("src/a.ts", text)]);
        StagedSource {
            description: "d".into(),
            drafts: Arc::new(snapshot_dir(d.path(), &b, &m).unwrap()),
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
        let c = card(&s, &b, &b, &report, "c").unwrap();
        let id = c.id.clone();
        assert!(p.publish(seq, c, report));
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
        let c = card(&s, &b, &b, &report, "c").unwrap();
        assert!(!p.publish(slow, c, report));
        assert!(p.card().is_none(), "staging cleared the old card");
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
        assert!(p.take_approved().is_some() && p.take_approved().is_none());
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

    #[test]
    fn snapshot_ignores_unchanged_drafts() {
        let b = base();
        let d = drafts(&[("src/a.ts", "a\n"), ("src/b.ts", "B\n")]);
        let set = snapshot_dir(d.path(), &b, &manifest(&b)).unwrap();
        assert_eq!(
            set.overlay.files.keys().collect::<Vec<_>>(),
            vec!["src/b.ts"]
        );
        assert!(matches!(
            set.overlay.files["src/b.ts"],
            OverlayEntry::Edited { .. }
        ));
        assert_eq!(set.digest, set.overlay.digest());
        // Nothing changed, or no drafts at all: nothing to propose.
        let same = drafts(&[("src/a.ts", "a\n")]);
        assert_eq!(
            snapshot_dir(same.path(), &b, &manifest(&b)).unwrap_err(),
            NO_CHANGE
        );
        assert_eq!(
            snapshot_dir(&same.path().join("none"), &b, &manifest(&b)).unwrap_err(),
            NO_CHANGE
        );
    }

    #[test]
    fn snapshot_pins_the_digest_against_a_later_edit() {
        let b = base();
        let d = drafts(&[("src/a.ts", "A\n")]);
        let set = snapshot_dir(d.path(), &b, &manifest(&b)).unwrap();
        let before = set.clone();
        std::fs::write(d.path().join("src/a.ts"), "changed after\n").unwrap();
        assert_eq!(set, before);
        assert_eq!(set.digest, set.overlay.digest());
        let again = snapshot_dir(d.path(), &b, &manifest(&b)).unwrap();
        assert_ne!(again.digest, set.digest);
    }

    #[test]
    fn snapshot_new_deleted_and_carried() {
        let b = base();
        let m = manifest(&b);
        // The active overlay edited a.ts and added c.ts; the effective tree has both.
        let mut eff = b.clone();
        eff.files.insert("src/a.ts".into(), b"A\n".to_vec());
        eff.files.insert("src/c.ts".into(), b"c\n".to_vec());
        // The drafts: delete b.ts (a base file), delete c.ts (an overlay file), add d.ts.
        let d = drafts(&[
            ("src/b.ts.deleted", ""),
            ("src/c.ts.deleted", ""),
            ("src/d.ts", "d\n"),
        ]);
        let set = snapshot_dir(d.path(), &eff, &m).unwrap();
        let o = &set.overlay.files;
        assert!(
            matches!(o["src/a.ts"], OverlayEntry::Edited { .. }),
            "carried over"
        );
        assert!(matches!(o["src/b.ts"], OverlayEntry::Deleted { .. }));
        assert!(!o.contains_key("src/c.ts"));
        assert!(matches!(o["src/d.ts"], OverlayEntry::New { .. }));
        // The overlay applies to the base and gives the intended tree.
        let applied = set.overlay.apply(&b).unwrap();
        assert_eq!(applied.files["src/a.ts"], b"A\n");
        assert!(!applied.files.contains_key("src/b.ts"));
        // A draft back at the base's content drops the edit.
        let back = drafts(&[("src/a.ts", "a\n")]);
        let set = snapshot_dir(back.path(), &eff, &m).unwrap();
        assert!(!set.overlay.files.contains_key("src/a.ts"));
    }

    #[test]
    fn snapshot_refuses_bad_drafts_with_clear_text() {
        let b = base();
        let m = manifest(&b);
        let err = |files: &[(&str, &str)]| snapshot_dir(drafts(files).path(), &b, &m).unwrap_err();
        assert!(err(&[("src/nope.ts.deleted", "")])
            .contains("src/nope.ts: cannot be deleted, it is not a file of the current source"));
        assert!(err(&[("src/a.ts.deleted", "x")]).contains("must be an empty file"));
        assert!(err(&[("src/a.ts.deleted", ""), ("src/a.ts", "x")]).contains("keep one"));
        assert!(err(&[("node_modules/x/index.js", "x")]).contains("unsafe or unsupported path"));
        assert!(err(&[("other/a.ts", "x")]).contains("under src/"));
        assert!(err(&[("src/a.css", "x")]).contains("unsafe or unsupported path"));
        assert!(err(&[("build-config.json.deleted", "")]).contains("unsafe or unsupported path"));
    }

    #[test]
    fn snapshot_caps_enforced() {
        let b = base();
        let m = manifest(&b);
        // One file over the per-file cap.
        let big = "x".repeat(MAX_FILE_BYTES + 1);
        let e = snapshot_dir(drafts(&[("src/a.ts", &big)]).path(), &b, &m).unwrap_err();
        assert!(e.contains("src/a.ts"), "{e}");
        // Too many files.
        let many: Vec<(String, String)> = (0..=MAX_FILES)
            .map(|i| (format!("src/n{i}.ts"), "x".into()))
            .collect();
        let refs: Vec<(&str, &str)> = many.iter().map(|(p, b)| (p.as_str(), b.as_str())).collect();
        let e = snapshot_dir(drafts(&refs).path(), &b, &m).unwrap_err();
        assert!(e.contains("more than"), "{e}");
        // Over the total: nine 480 KiB files.
        let chunk = "y".repeat(480 * 1024);
        let names: Vec<String> = (0..9).map(|i| format!("src/t{i}.ts")).collect();
        let refs: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), chunk.as_str())).collect();
        let e = snapshot_dir(drafts(&refs).path(), &b, &m).unwrap_err();
        assert!(e.contains("in total") || e.contains("at most"), "{e}");
        // The carried edits count toward the caps too: validate has the last word.
        let mut eff = b.clone();
        for i in 0..MAX_FILES {
            eff.files.insert(format!("src/c{i}.ts"), b"c".to_vec());
        }
        let e = snapshot_dir(drafts(&[("src/a.ts", "A\n")]).path(), &eff, &m).unwrap_err();
        assert!(e.contains("at most 128 files"), "{e}");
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
            interface: 1,
            created_ms: 1,
            smoke: super::super::generations::SmokeResults { results: vec![] },
            snapshot_digest: "d".into(),
            description: "d".into(),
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
        let d = drafts(&[("src/b.ts", "B\n")]);
        let set = snapshot_dir(d.path(), &eff.tree, &eff.manifest).unwrap();
        // The generation's edit is carried into the snapshot.
        assert!(set.overlay.files.contains_key("src/a.ts"));
        let staged = StagedSource {
            description: "d".into(),
            drafts: Arc::new(set),
            based_on: eff.generation,
            base_commit: eff.manifest.build_commit.clone(),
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
        // Both host functions refuse before touching the drafts.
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
    fn snapshot_refuses_symlinks_and_does_not_follow_them() {
        use std::os::unix::fs::symlink;
        let b = base();
        let m = manifest(&b);
        let outside = drafts(&[("secret.ts", "export const secret = 1;\n")]);
        // A symlinked directory inside the drafts.
        let d = drafts(&[("src/a.ts", "A\n")]);
        symlink(outside.path(), d.path().join("src/linked")).unwrap();
        let e = snapshot_dir(d.path(), &b, &m).unwrap_err();
        assert!(e.contains("only regular files"), "{e}");
        // A symlinked file.
        let d = drafts(&[("src/a.ts", "A\n")]);
        symlink(outside.path().join("secret.ts"), d.path().join("src/b.ts")).unwrap();
        assert!(snapshot_dir(d.path(), &b, &m)
            .unwrap_err()
            .contains("only regular files"));
        // A symlinked drafts root.
        let root = tempfile::tempdir().unwrap();
        symlink(d.path(), root.path().join("src-drafts")).unwrap();
        assert!(snapshot_dir(&root.path().join("src-drafts"), &b, &m).is_err());
    }

    #[test]
    fn only_a_running_tool_call_of_the_built_in_may_call_the_host_fns() {
        // The `ext` argument is a claim; the gate's record of the lease token's tool is the attribution.
        assert!(check_leased(Some("edit_source"), "edit_source", "x").is_ok());
        for leased in [None, Some("write"), Some("propose_source_change"), Some("")] {
            let e = check_leased(leased, "edit_source", "edits source").unwrap_err();
            assert_eq!(
                e,
                "BadHandle: only a running edit_source tool call of source-edit edits source"
            );
        }
    }

    #[test]
    fn only_source_edit_may_call_the_host_fns() {
        let edit: EditArgs =
            parse(r#"{"ext":"source-edit","path":"src/a.ts"}"#, "source_edit").unwrap();
        assert!(proposer_only(&edit.ext, "x").is_ok());
        for json in [
            r#"{"ext":"extension-install","path":"src/a.ts"}"#,
            r#"{"path":"src/a.ts"}"#,
            r#"{"ext":5,"path":"src/a.ts"}"#,
        ] {
            let a: EditArgs = parse(json, "source_edit").unwrap();
            let e = proposer_only(&a.ext, "edits source").unwrap_err();
            assert_eq!(e, "BadHandle: only source-edit edits source", "{json}");
        }
        let e = parse::<EditArgs>("not json", "source_edit").err().unwrap();
        assert!(e.starts_with("BadHandle: bad source_edit arguments"));
    }
}
