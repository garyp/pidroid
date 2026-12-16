//! APK-update reconciliation: on the first start after an APK update brings a new base, the active
//! overlay generation is checked against it, and whatever no longer fits is parked.
//!
//! Spec C, per overlay file, against the new base's manifest:
//!
//! - **base hash unchanged**: kept (a deleted file whose base file is unchanged is kept too);
//! - **the new base file equals the overlay's**: dropped, because it was upstreamed (a deleted file the new base no
//!   longer has is dropped the same way);
//! - **otherwise**: parked.
//!
//! An interface-version change ([`GenMeta::interface`] against the new base's manifest) parks every file without a
//! build. Otherwise the files that were kept are the **candidate tree** (the new base with those edits), which is built,
//! compiled and smoke tested ([`evaluate_candidate`]) before it boots; if that fails, the **whole overlay** is parked
//! and the original code boots (spec call 2): no part of a failing combination runs.
//!
//! What gets written, in this order, so a start that is cut off anywhere reruns cleanly:
//!
//! 1. the parked files, readable by the agent under `/workspace/src-parked/` ([`PARKED_DIR`]), and a notice record
//!    (`<data>/js/overlay/reconcile-notice.json`) that the Inbox item is still owed;
//! 2. the kept files as a new generation, whose `base_commit` is the new base's build commit (a kept file's base
//!    hash is unchanged, so its base content is the same at both commits), and the active one
//!    ([`GenerationStore::install`]: the generation is written and synced, then `active` is flipped, last);
//! 3. the old generation, parked.
//!
//! A cut before the flip leaves the old generation active on its old base commit, so the next start does it all again
//! (the unflipped directory is swept by [`GenerationStore::open`]); a cut after the flip finds the new generation active
//! on the new base, and nothing is left to do but the item. The old generation is parked last, so it is never parked
//! while it is the only thing the user has.
//!
//! A check that could not run (the converter timed out or was killed, the disk is full, the sandbox could not start:
//! [`CandidateReport::retryable`]) says nothing about the code, so it parks nothing and files no item: the original code
//! boots for this start (`active` is cleared, and a record names the generation, [`DEFERRED_FILE`]), and the next start
//! puts the generation back and checks again. Only a failure of the code parks the whole overlay.
//!
//! Reconciliation is not a boot: it never counts for the boot watchdog ([`super::watchdog`]) and files no watchdog
//! notice. A failed evaluation parks the overlay by itself, so the watchdog meets the base (or a new generation, whose
//! first real boot it counts as usual).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use pidroid_bundle::Tree;
use serde::{Deserialize, Serialize};

use super::cache::{BytecodeCache, CacheKey, CachedBuild};
use super::candidate::{evaluate_candidate, CandidateEnv, CandidateReport};
use super::card::cut_chars;
use super::generations::{replace_atomic, GenMeta, GenerationStore, SmokeResults};
use super::overlay::{hex_sha256, Overlay, OverlayEntry};
use super::proposal::{ProposedCommit, StagedSource};
use super::source::{install_base, BaseTree};
use crate::broker::Clock;

/// Where parked edits stay readable for the agent, under the workspace mount: one folder per update, named for its build.
pub const PARKED_DIR: &str = "/workspace/src-parked";
/// The file in [`PARKED_DIR`] that says why each file is there.
pub const WHY_FILE: &str = "PARKED.md";
/// Most paths a notice names.
const NOTICE_PATHS: usize = 20;
/// The notice record: the Inbox item reconciliation owes, until it is filed.
const NOTICE_FILE: &str = "reconcile-notice.json";
/// The generation whose check could not run, to be checked again at the next start.
const DEFERRED_FILE: &str = "reconcile-deferred.json";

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
}

/// One overlay file that no longer fits, with its content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParkedFile {
    pub path: String,
    /// What the user's edit was; `Deleted` carries no bytes.
    pub entry: OverlayEntry,
    /// In plain words, for the agent.
    pub reason: String,
}

/// What became of the overlay as a whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The files that were kept (maybe none) are what runs on the new base.
    Applied,
    /// Nothing runs: every file is parked. The reason is for the user.
    WholeParked(String),
    /// The check could not run (not the code's fault): nothing is parked, and the next start checks again.
    Deferred(String),
}

/// The result of [`reconcile`]; nothing is written yet.
#[derive(Debug)]
pub struct Reconciled {
    pub kept: Overlay,
    /// Paths the new base now has itself.
    pub dropped: Vec<String>,
    pub parked: Vec<ParkedFile>,
    pub outcome: Outcome,
    /// The passing evaluation of `kept` (its bytecode is cached by the install); none when nothing was built.
    pub candidate: Option<CandidateReport>,
}

fn park(path: &str, entry: &OverlayEntry, reason: &str) -> ParkedFile {
    ParkedFile {
        path: path.to_string(),
        entry: entry.clone(),
        reason: reason.to_string(),
    }
}

/// Applies spec C to `overlay` (the generation `old` holds) against `new_base`. Builds and smoke tests the files that were
/// kept as one tree; a failure parks all of them. Writes nothing.
pub async fn reconcile(
    env: &ReconcileEnv,
    old: &GenMeta,
    overlay: &Overlay,
    new_base: &BaseTree,
) -> Reconciled {
    let all_parked = |reason: &str, why: &str| Reconciled {
        kept: Overlay::default(),
        dropped: Vec::new(),
        parked: overlay
            .files
            .iter()
            .map(|(path, entry)| park(path, entry, why))
            .collect(),
        outcome: Outcome::WholeParked(reason.to_string()),
        candidate: None,
    };
    if old.interface != new_base.manifest.interface_version {
        return all_parked(
            "the way PiDroid's code talks to the app changed in this update",
            "PiDroid's code and the app now talk to each other in a new way, so no edit made before the update can run",
        );
    }
    let mut kept = Overlay::default();
    let mut dropped = Vec::new();
    let mut parked = Vec::new();
    for (path, entry) in &overlay.files {
        let now = new_base.manifest.files.get(path);
        match entry {
            OverlayEntry::Edited { bytes, base_hash } => match now {
                Some(h) if h == base_hash => {
                    kept.files.insert(path.clone(), entry.clone());
                }
                Some(h) if *h == hex_sha256(bytes) => dropped.push(path.clone()),
                Some(_) => parked.push(park(
                    path,
                    entry,
                    "PiDroid changed this file in the update, and your edit was made to the old version",
                )),
                None => parked.push(park(
                    path,
                    entry,
                    "PiDroid no longer has this file after the update",
                )),
            },
            OverlayEntry::New { bytes } => match now {
                None => {
                    kept.files.insert(path.clone(), entry.clone());
                }
                Some(h) if *h == hex_sha256(bytes) => dropped.push(path.clone()),
                Some(_) => parked.push(park(
                    path,
                    entry,
                    "PiDroid now has its own file at this path, different from yours",
                )),
            },
            OverlayEntry::Deleted { base_hash } => match now {
                Some(h) if h == base_hash => {
                    kept.files.insert(path.clone(), entry.clone());
                }
                None => dropped.push(path.clone()),
                Some(_) => parked.push(park(
                    path,
                    entry,
                    "you deleted this file, and PiDroid changed it in the update",
                )),
            },
        }
    }
    if kept.files.is_empty() {
        return Reconciled {
            kept,
            dropped,
            parked,
            outcome: Outcome::Applied,
            candidate: None,
        };
    }
    // The candidate tree: the new base with the kept edits, checked as one.
    let verdict = evaluate_kept(env, old, &kept, new_base).await;
    match verdict {
        Ok(report) => Reconciled {
            kept,
            dropped,
            parked,
            outcome: Outcome::Applied,
            candidate: Some(report),
        },
        Err(Failure::Transient(why)) => Reconciled {
            kept,
            dropped,
            parked,
            outcome: Outcome::Deferred(why),
            candidate: None,
        },
        Err(Failure::Code(why)) => {
            let combined = "your edits together did not start on the new version of PiDroid";
            parked.extend(kept.files.iter().map(|(p, e)| park(p, e, combined)));
            parked.sort_by(|a, b| a.path.cmp(&b.path));
            Reconciled {
                kept: Overlay::default(),
                dropped,
                parked,
                outcome: Outcome::WholeParked(why),
                candidate: None,
            }
        }
    }
}

/// Why `kept` did not pass.
enum Failure {
    /// The code failed to build or start on the new base.
    Code(String),
    /// The check could not run.
    Transient(String),
}

/// The evaluation of `kept` on `new_base`: the passing report, or the failure in plain words.
async fn evaluate_kept(
    env: &ReconcileEnv,
    old: &GenMeta,
    kept: &Overlay,
    new_base: &BaseTree,
) -> Result<CandidateReport, Failure> {
    let base_tree = new_base.load_tree_verified().map_err(|e| {
        Failure::Transient(format!(
            "PiDroid could not read its new code to check your edits: {e}"
        ))
    })?;
    let proposed = ProposedCommit {
        overlay: kept.clone(),
        digest: kept.digest(),
        commit: old.commit.clone(),
        messages: Vec::new(),
        outside_src: 0,
    };
    // Built on the generation that is active now (the old one), against the new base: what `is_current` asks.
    let staged = StagedSource {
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
        Err(if report.retryable {
            Failure::Transient(text)
        } else {
            Failure::Code(text)
        })
    }
}

/// What the user is told, once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartReport {
    /// Paths parked for the agent to re-apply (all of them, capped for the notice by [`Self::notice_paths`]).
    pub parked: Vec<String>,
    /// Paths dropped because the new base has them.
    pub dropped: Vec<String>,
    /// Set when the whole overlay was parked, with the reason.
    pub whole: Option<String>,
    /// The generation the kept files became, when there were any (not in the notice record, which is written first).
    #[serde(skip)]
    pub generation: Option<u64>,
}

impl StartReport {
    /// Whether the user gets an Inbox item: only when something was parked.
    pub fn notice_needed(&self) -> bool {
        !self.parked.is_empty()
    }

    /// The paths the notice names.
    pub fn notice_paths(&self) -> Vec<&str> {
        self.parked
            .iter()
            .take(NOTICE_PATHS)
            .map(String::as_str)
            .collect()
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

/// Opens the generation store of `root` and runs [`reconcile_with`].
pub async fn reconcile_on_start(
    root: &Path,
    evaluator: Arc<dyn Evaluate>,
    clock: Arc<dyn Clock>,
) -> std::io::Result<Option<StartReport>> {
    let at = root.to_path_buf();
    let store = blocking(move || GenerationStore::open(&at).map_err(io_of)).await?;
    let env = ReconcileEnv {
        root: root.to_path_buf(),
        store: Arc::new(store),
        evaluator,
        clock,
    };
    reconcile_with(&env).await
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

/// Reconciles the active generation with the installed base when they no longer match (the base build commit differs, or
/// a file's base hash does), and writes the result. `Ok(Some(report))` is something to tell the user, a fresh one or one
/// a cut-off start left owed ([`StartReport::notice_needed`]); file it, then call [`clear_notice_record`]. `Err` leaves
/// the old generation active (the next start tries again).
pub async fn reconcile_with(env: &ReconcileEnv) -> std::io::Result<Option<StartReport>> {
    let (root, store) = (env.root.clone(), env.store.clone());
    let prep = blocking(move || {
        resume_deferred(&root, &store)?;
        let Some((id, overlay, meta)) = store.read_active()? else {
            return Ok(Prep::Nothing);
        };
        let base = install_base(&root)?;
        let fits = meta.base_commit == base.manifest.repo_commit
            && overlay.validate(&base.manifest).is_ok();
        Ok(if fits {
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
        return Ok(read_notice_record(&env.root));
    };
    let rec = reconcile(env, &meta, &overlay, &base).await;
    let (root, store, now) = (env.root.clone(), env.store.clone(), env.clock.now_ms());
    blocking(move || persist(&root, &store, id, &meta, &base, rec, now))
        .await
        .map(Some)
}

/// Writes what [`reconcile`] decided, in the order the module's text gives.
fn persist(
    root: &Path,
    store: &GenerationStore,
    old_id: u64,
    old: &GenMeta,
    base: &BaseTree,
    rec: Reconciled,
    now_ms: u64,
) -> std::io::Result<StartReport> {
    let mut report = StartReport {
        parked: rec.parked.iter().map(|p| p.path.clone()).collect(),
        dropped: rec.dropped.clone(),
        whole: match &rec.outcome {
            Outcome::WholeParked(why) => Some(why.clone()),
            Outcome::Applied | Outcome::Deferred(_) => None,
        },
        generation: None,
    };
    if let Outcome::Deferred(why) = &rec.outcome {
        // The check could not run: nothing is parked or reported. The original code boots now, and the next start checks
        // again. The record goes first, so a cut between the steps loses nothing (the generation is still active).
        log::warn!(target: "pidroid::jsbuild", "checking generation {old_id} against the updated PiDroid did not run: {why}; the original code boots, and the next start checks again");
        replace_atomic(
            &root.join("js").join("overlay").join(DEFERRED_FILE),
            old_id.to_string().as_bytes(),
        )?;
        store.activate(None)?;
        return Ok(StartReport::default());
    }
    // 1. What the agent can read, and the item that is owed (an item an earlier cut-off run owed, for files that are
    // not parked now, is withdrawn).
    if rec.parked.is_empty() {
        clear_notice_record(root);
    } else {
        write_parked(root, &base.manifest.build_commit, &rec.parked)?;
        write_notice_record(root, &report)?;
    }
    if rec.kept.files.is_empty() {
        // Nothing of the overlay runs on the new base: the old generation is set aside, and the original code boots.
        let why = match &rec.outcome {
            Outcome::WholeParked(why) => format!("it did not fit the updated PiDroid: {why}"),
            Outcome::Deferred(_) => unreachable!("returned above"),
            Outcome::Applied if rec.parked.is_empty() => {
                "all of its changes are now part of PiDroid".to_string()
            }
            Outcome::Applied => "none of its edits fit the updated PiDroid".to_string(),
        };
        store.park(old_id, &cut_chars(&why, 200))?;
        return Ok(report);
    }
    // 2. The kept files, as a new generation made against the new base.
    let base_tree = base.load_tree_verified()?;
    let tree = rec
        .kept
        .apply(&base_tree)
        .map_err(|e| std::io::Error::other(format!("the kept edits do not apply: {e}")))?;
    if let Some(candidate) = &rec.candidate {
        cache_build(root, base, &base_tree, &tree, candidate);
    }
    let meta = GenMeta {
        base_commit: base.manifest.repo_commit.clone(),
        commit: old.commit.clone(),
        interface: base.manifest.interface_version,
        created_ms: now_ms,
        smoke: rec
            .candidate
            .as_ref()
            .map_or_else(SmokeResults::default, |c| {
                SmokeResults::from_steps(&c.smoke)
            }),
        snapshot_digest: hex(&rec.kept.digest()),
        description: old.description.clone(),
    };
    let id = store.install(&rec.kept, meta)?;
    report.generation = Some(id);
    // 3. The old generation, last. A failure here only leaves a stale generation in Settings' list.
    if let Err(e) = store.park(
        old_id,
        &format!("it was made for the earlier PiDroid; generation {id} carries its edits forward"),
    ) {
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
        cache.evict(&[key.clone(), key_of(base_tree)]);
        Ok(())
    });
    if let Err(e) = put {
        log::warn!(target: "pidroid::jsbuild", "caching the reconciled build: {e}");
    }
}

/// `<root>/vfs/workspace/src-parked`, the directory [`PARKED_DIR`] names.
fn parked_dir(root: &Path) -> PathBuf {
    root.join("vfs").join("workspace").join("src-parked")
}

/// The folder of one update's parked files under [`PARKED_DIR`]: the new base's build commit, cut to safe characters.
fn update_folder(build_commit: &str) -> String {
    let name: String = build_commit
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if name.is_empty() {
        "update".to_string()
    } else {
        name
    }
}

/// Writes the parked files as drafts the agent can read, in `src-parked/<build commit>/`: `<path>` with its content,
/// `<path>.deleted` (empty) for a deletion, and [`WHY_FILE`]. Each update has a folder of its own, so edits an earlier
/// update parked and the agent has not re-applied yet stay where they are; only the folder of this very build is replaced
/// (a rerun after a cut-off), whole, through a temp folder, so a write cut off leaves nothing half done. Whatever the
/// agent left in the place of a folder (a file, a link) is removed first, never written through.
fn write_parked(root: &Path, build_commit: &str, parked: &[ParkedFile]) -> std::io::Result<()> {
    let top = parked_dir(root);
    let workspace = top.parent().expect("a directory under the workspace");
    std::fs::create_dir_all(workspace)?;
    remove_unless_dir(&top)?;
    std::fs::create_dir_all(&top)?;
    let folder = update_folder(build_commit);
    let dir = top.join(&folder);
    let tmp = top.join(format!(".{folder}.tmp"));
    remove_any(&tmp)?;
    std::fs::create_dir(&tmp)?;
    let mut why = format!(
        "# Edits parked by the PiDroid update to build {build_commit}\n\n\
         PiDroid was updated, and these edits of yours no longer fit the new code. To put one back, make the \
         change again on the current file in the PiDroid repository (using the copy here), commit it and call propose_source_change. \
         A file named `<path>.deleted` marks a file you had deleted.\n\n"
    );
    for p in parked {
        let (name, bytes): (String, &[u8]) = match &p.entry {
            OverlayEntry::Edited { bytes, .. } | OverlayEntry::New { bytes } => {
                (p.path.clone(), bytes)
            }
            OverlayEntry::Deleted { .. } => (format!("{}.deleted", p.path), b""),
        };
        let target = tmp.join(&name);
        std::fs::create_dir_all(target.parent().expect("a path under src/"))?;
        std::fs::write(&target, bytes)?;
        why.push_str(&format!("- `{name}`: {}\n", p.reason));
    }
    std::fs::write(tmp.join(WHY_FILE), why)?;
    remove_any(&dir)?;
    std::fs::rename(&tmp, &dir)?;
    crate::datadir::sync_dir(&top)
}

/// Removes `path` (a file, a link, or a directory with what is in it); absent is fine.
fn remove_any(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Removes `path` unless it is a real directory.
fn remove_unless_dir(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(()),
        _ => remove_any(path),
    }
}

fn deferred_path(root: &Path) -> PathBuf {
    root.join("js").join("overlay").join(DEFERRED_FILE)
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
/// the active one again. Anything else (another generation active, the generation gone or parked) forgets the record.
fn resume_deferred(root: &Path, store: &GenerationStore) -> std::io::Result<()> {
    let Ok(text) = std::fs::read_to_string(deferred_path(root)) else {
        return Ok(());
    };
    let id: Option<u64> = text.trim().parse().ok();
    let open = id.filter(|id| {
        store.active_generation().is_none()
            && store
                .list()
                .iter()
                .any(|g| g.id == *id && g.parked.is_none())
    });
    if let Some(id) = open {
        store.activate(Some(id))?;
    }
    clear_deferred(root);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::SystemClock;
    use crate::jsbuild::source::BaseManifest;
    use std::sync::Mutex;

    const OLD: &str = "oldcommit";
    const NEW: &str = "newcommit";

    /// Evaluates without building: the candidate passes unless `fail_if` says the tree's overlay fails.
    struct Fake {
        seen: Mutex<Vec<Vec<String>>>,
        /// The next evaluations fail for a reason that is not the code's (a fault hook: a converter timeout).
        transient: std::sync::atomic::AtomicBool,
        fail_if: Box<dyn Fn(&Overlay) -> bool + Send + Sync>,
    }

    impl Fake {
        fn passing() -> Arc<Self> {
            Self::failing_when(|_| false)
        }

        fn failing_when(f: impl Fn(&Overlay) -> bool + Send + Sync + 'static) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                transient: std::sync::atomic::AtomicBool::new(false),
                fail_if: Box::new(f),
            })
        }

        fn transient(self: Arc<Self>, on: bool) -> Arc<Self> {
            self.transient
                .store(on, std::sync::atomic::Ordering::SeqCst);
            self
        }

        fn calls(&self) -> usize {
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
            if self.transient.load(std::sync::atomic::Ordering::SeqCst) {
                let step = crate::jsbuild::SmokeStep {
                    name: "boot",
                    ok: false,
                    detail: "the sandbox for the smoke suite could not start".into(),
                };
                let mut failed = CandidateReport::for_test(staged, false, vec![step]);
                failed.build = Ok(());
                failed.retryable = true;
                failed
            } else if (self.fail_if)(o) {
                let step = crate::jsbuild::SmokeStep {
                    name: "turn",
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

    fn write_base(root: &Path, commit: &str, interface: u32, files: &[(&str, &str)]) -> BaseTree {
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
        BaseTree { dir, manifest: m }
    }

    fn edited(old_text: &str, new_text: &str) -> OverlayEntry {
        OverlayEntry::Edited {
            bytes: new_text.as_bytes().to_vec(),
            base_hash: hex_sha256(old_text.as_bytes()),
        }
    }

    fn gen_meta(commit: &str) -> GenMeta {
        GenMeta {
            base_commit: commit.into(),
            commit: commit.into(),
            interface: crate::agent::INTERFACE_VERSION,
            created_ms: 1,
            smoke: Default::default(),
            snapshot_digest: "d".into(),
            description: "make it blue".into(),
        }
    }

    /// A data directory whose installed base is `old_files` at [`OLD`] with `overlay` as the active generation (and the
    /// install_base stamp matching a base the test then replaces with `new_files` at [`NEW`]).
    struct Fixture {
        dir: tempfile::TempDir,
        old_id: u64,
        new_base: BaseTree,
    }

    fn fixture(
        old_files: &[(&str, &str)],
        overlay: Overlay,
        new_files: &[(&str, &str)],
        new_interface: u32,
    ) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(dir.path()).unwrap();
        write_base(dir.path(), OLD, crate::agent::INTERFACE_VERSION, old_files);
        let old_id = store.install(&overlay, gen_meta(OLD)).unwrap();
        // The update: the new base is unpacked. The stamp is what `install_base` checks; `reconcile_with` reads the
        // base through it, so it must name the archive the test's base stands in for.
        let new_base = write_base(dir.path(), NEW, new_interface, new_files);
        std::fs::write(
            dir.path().join("js/base").join(crate::resources::STAMP),
            super::super::source::BASE_SHA256,
        )
        .unwrap();
        Fixture {
            dir,
            old_id,
            new_base,
        }
    }

    fn env_for(f: &Fixture, ev: Arc<Fake>) -> ReconcileEnv {
        ReconcileEnv {
            root: f.dir.path().to_path_buf(),
            store: Arc::new(GenerationStore::open(f.dir.path()).unwrap()),
            evaluator: ev,
            clock: Arc::new(SystemClock),
        }
    }

    fn overlay_of(entries: Vec<(&str, OverlayEntry)>) -> Overlay {
        Overlay {
            files: entries
                .into_iter()
                .map(|(p, e)| (p.to_string(), e))
                .collect(),
        }
    }

    async fn run(f: &Fixture, ev: &Arc<Fake>) -> Reconciled {
        let env = env_for(f, ev.clone());
        let (id, overlay, meta) = env.store.read_active().unwrap().unwrap();
        assert_eq!(id, f.old_id);
        reconcile(&env, &meta, &overlay, &f.new_base).await
    }

    const A0: &str = "a v0\n";
    const A1: &str = "a v1\n";
    const A_EDIT: &str = "a mine\n";
    const B0: &str = "b v0\n";

    #[tokio::test]
    async fn unchanged_base_keeps() {
        let o = overlay_of(vec![("src/a.ts", edited(A0, A_EDIT))]);
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            o.clone(),
            &[("src/a.ts", A0), ("src/b.ts", "b v1\n")],
            crate::agent::INTERFACE_VERSION,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert_eq!(r.kept, o);
        assert!(r.dropped.is_empty() && r.parked.is_empty());
        assert_eq!(r.outcome, Outcome::Applied);
        assert_eq!(ev.calls(), 1, "the kept tree is evaluated");
    }

    #[tokio::test]
    async fn identical_to_new_base_drops() {
        let o = overlay_of(vec![("src/a.ts", edited(A0, A1))]);
        let f = fixture(
            &[("src/a.ts", A0)],
            o,
            &[("src/a.ts", A1)],
            crate::agent::INTERFACE_VERSION,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert_eq!(r.dropped, vec!["src/a.ts".to_string()]);
        assert!(r.kept.files.is_empty() && r.parked.is_empty());
        assert_eq!(ev.calls(), 0, "nothing is left to run");
    }

    #[tokio::test]
    async fn changed_base_parks() {
        let o = overlay_of(vec![("src/a.ts", edited(A0, A_EDIT))]);
        let f = fixture(
            &[("src/a.ts", A0)],
            o,
            &[("src/a.ts", A1)],
            crate::agent::INTERFACE_VERSION,
        );
        let r = run(&f, &Fake::passing()).await;
        assert!(r.kept.files.is_empty() && r.dropped.is_empty());
        assert_eq!(r.parked.len(), 1);
        assert_eq!(r.parked[0].path, "src/a.ts");
        assert_eq!(r.outcome, Outcome::Applied);
    }

    #[tokio::test]
    async fn deleted_file_with_changed_base_parks() {
        let o = overlay_of(vec![(
            "src/a.ts",
            OverlayEntry::Deleted {
                base_hash: hex_sha256(A0.as_bytes()),
            },
        )]);
        let f = fixture(
            &[("src/a.ts", A0)],
            o,
            &[("src/a.ts", A1)],
            crate::agent::INTERFACE_VERSION,
        );
        let r = run(&f, &Fake::passing()).await;
        assert_eq!(r.parked.len(), 1);
        assert!(matches!(r.parked[0].entry, OverlayEntry::Deleted { .. }));
        assert!(r.kept.files.is_empty());
    }

    #[tokio::test]
    async fn new_file_that_now_exists_in_the_base_parks() {
        let o = overlay_of(vec![(
            "src/n.ts",
            OverlayEntry::New {
                bytes: b"mine\n".to_vec(),
            },
        )]);
        let f = fixture(
            &[("src/a.ts", A0)],
            o,
            &[("src/a.ts", A0), ("src/n.ts", "theirs\n")],
            crate::agent::INTERFACE_VERSION,
        );
        let r = run(&f, &Fake::passing()).await;
        assert_eq!(r.parked.len(), 1);
        assert_eq!(r.parked[0].path, "src/n.ts");
        assert!(r.kept.files.is_empty() && r.dropped.is_empty());
    }

    #[tokio::test]
    async fn mixed_overlay_is_evaluated_as_a_whole() {
        // Each file passes its own rule (the base file is unchanged), but the two together fail the smoke suite.
        let o = overlay_of(vec![
            ("src/a.ts", edited(A0, A_EDIT)),
            ("src/b.ts", edited(B0, "b mine\n")),
            ("src/c.ts", edited("c v0\n", "c mine\n")),
        ]);
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0), ("src/c.ts", "c v0\n")],
            o,
            // c changed upstream (parked by its own rule); a and b are unchanged.
            &[("src/a.ts", A0), ("src/b.ts", B0), ("src/c.ts", "c v1\n")],
            crate::agent::INTERFACE_VERSION,
        );
        let ev = Fake::failing_when(|o| {
            o.files.contains_key("src/a.ts") && o.files.contains_key("src/b.ts")
        });
        let r = run(&f, &ev).await;
        assert!(matches!(&r.outcome, Outcome::WholeParked(w) if w.contains("smoke step turn")));
        assert!(r.kept.files.is_empty(), "no part boots");
        let paths: Vec<&str> = r.parked.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["src/a.ts", "src/b.ts", "src/c.ts"]);
        assert_eq!(
            *ev.seen.lock().unwrap(),
            vec![vec!["src/a.ts".to_string(), "src/b.ts".to_string()]],
            "the candidate holds the files that were kept, evaluated once"
        );
        // Persisting it: the old generation is parked, nothing new is active, the base boots.
        let env = env_for(&f, ev.clone());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(report.whole.is_some() && report.notice_needed());
        assert_eq!(env.store.active_generation(), None);
        assert!(env
            .store
            .list()
            .iter()
            .all(|g| g.id != f.old_id || g.parked.is_some()));
    }

    #[tokio::test]
    async fn interface_change_parks_everything_without_a_build() {
        let o = overlay_of(vec![
            ("src/a.ts", edited(A0, A_EDIT)),
            ("src/b.ts", edited(B0, "b v1\n")),
        ]);
        // b would be dropped as upstreamed, a kept: the interface change parks both and builds nothing.
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            o,
            &[("src/a.ts", A0), ("src/b.ts", "b v1\n")],
            crate::agent::INTERFACE_VERSION + 1,
        );
        let ev = Fake::passing();
        let r = run(&f, &ev).await;
        assert_eq!(r.parked.len(), 2);
        assert!(r.kept.files.is_empty() && r.dropped.is_empty());
        assert!(matches!(r.outcome, Outcome::WholeParked(_)));
        assert_eq!(ev.calls(), 0);
    }

    #[tokio::test]
    async fn nothing_parked_files_no_inbox_item() {
        let o = overlay_of(vec![
            ("src/a.ts", edited(A0, A_EDIT)),
            ("src/b.ts", edited(B0, "b v1\n")),
        ]);
        // a is kept, b is upstreamed: one new generation on the new base, no item.
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            o,
            &[("src/a.ts", A0), ("src/b.ts", "b v1\n")],
            crate::agent::INTERFACE_VERSION,
        );
        let env = env_for(&f, Fake::passing());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(!report.notice_needed());
        assert_eq!(report.dropped, vec!["src/b.ts".to_string()]);
        assert!(read_notice_record(f.dir.path()).is_none());
        assert!(!parked_dir(f.dir.path()).exists());
        // The new generation: only the kept file, stamped with the new base, and a later proposal is current on it.
        let id = report.generation.unwrap();
        assert_ne!(id, f.old_id);
        let (active, overlay, meta) = env.store.read_active().unwrap().unwrap();
        assert_eq!(active, id);
        assert_eq!(meta.base_commit, NEW);
        assert_eq!(meta.description, "make it blue");
        assert_eq!(overlay.files.keys().collect::<Vec<_>>(), ["src/a.ts"]);
        overlay.validate(&f.new_base.manifest).unwrap();
        let staged = StagedSource {
            description: "x".into(),
            proposed: Arc::new(ProposedCommit::for_test(overlay.clone())),
            based_on: Some(id),
            base_commit: NEW.into(),
        };
        assert!(staged.is_current(&env.store, NEW));
        // The old one is parked, and a second start has nothing to do.
        let old = env
            .store
            .list()
            .into_iter()
            .find(|g| g.id == f.old_id)
            .unwrap();
        assert!(old.parked.is_some());
        let again = reconcile_with(&env).await.unwrap();
        assert!(again.is_none());
    }

    #[tokio::test]
    async fn parked_files_are_readable_and_the_item_is_owed_once() {
        let o = overlay_of(vec![
            ("src/a.ts", edited(A0, A_EDIT)),
            ("src/b.ts", edited(B0, "b mine\n")),
            (
                "src/gone.ts",
                OverlayEntry::Deleted {
                    base_hash: hex_sha256(b"g0\n"),
                },
            ),
        ]);
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0), ("src/gone.ts", "g0\n")],
            o,
            &[("src/a.ts", A1), ("src/b.ts", B0), ("src/gone.ts", "g1\n")],
            crate::agent::INTERFACE_VERSION,
        );
        let env = env_for(&f, Fake::passing());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert_eq!(report.parked, ["src/a.ts", "src/gone.ts"]);
        let dir = parked_dir(f.dir.path()).join(update_folder(NEW));
        assert_eq!(
            std::fs::read_to_string(dir.join("src/a.ts")).unwrap(),
            A_EDIT
        );
        assert_eq!(std::fs::read(dir.join("src/gone.ts.deleted")).unwrap(), b"");
        let why = std::fs::read_to_string(dir.join(WHY_FILE)).unwrap();
        assert!(
            why.contains("src/a.ts") && why.contains("propose_source_change"),
            "{why}"
        );
        // b is kept in the new generation.
        let (_, overlay, _) = env.store.read_active().unwrap().unwrap();
        assert_eq!(overlay.files.keys().collect::<Vec<_>>(), ["src/b.ts"]);
        // The item is still owed until it is filed; a restart before that gets the same report.
        let owed = StartReport {
            generation: None,
            ..report.clone()
        };
        assert_eq!(reconcile_with(&env).await.unwrap(), Some(owed));
        clear_notice_record(f.dir.path());
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
    }

    #[tokio::test]
    async fn reconcile_is_idempotent_if_interrupted() {
        let o = overlay_of(vec![
            ("src/a.ts", edited(A0, A_EDIT)),
            ("src/b.ts", edited(B0, "b mine\n")),
        ]);
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            o,
            &[("src/a.ts", A1), ("src/b.ts", B0)],
            crate::agent::INTERFACE_VERSION,
        );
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
        // The next start (a fresh store sweeps the unflipped directory) does it all again, cleanly.
        let env = env_for(&f, Fake::passing());
        let ids: Vec<u64> = env.store.list().iter().map(|g| g.id).collect();
        assert_eq!(ids, [f.old_id], "no half-written generation is left");
        let report = reconcile_with(&env).await.unwrap().unwrap();
        let id = report.generation.unwrap();
        assert_eq!(env.store.active_generation(), Some(id));
        let listed = env.store.list();
        assert_eq!(listed.len(), 2);
        assert!(listed
            .iter()
            .find(|g| g.id == f.old_id)
            .unwrap()
            .parked
            .is_some());
        assert_eq!(report.parked, ["src/a.ts"]);
        // And a cut after the flip (the old generation not yet parked) finds nothing left to do.
        assert_eq!(
            read_notice_record(f.dir.path()).as_ref(),
            Some(&StartReport {
                generation: None,
                ..report.clone()
            }),
            "the owed item survives"
        );
        assert_eq!(
            reconcile_with(&env).await.unwrap(),
            Some(StartReport {
                generation: None,
                ..report
            })
        );
    }

    #[tokio::test]
    async fn a_check_that_could_not_run_parks_nothing_and_the_next_start_retries() {
        let o = overlay_of(vec![
            ("src/a.ts", edited(A0, A_EDIT)),
            ("src/b.ts", edited(B0, "b mine\n")),
        ]);
        let f = fixture(
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            o.clone(),
            &[("src/a.ts", A0), ("src/b.ts", B0)],
            crate::agent::INTERFACE_VERSION,
        );
        // The converter times out: nothing is parked, no item is filed, the original code boots.
        let env = env_for(&f, Fake::passing().transient(true));
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(!report.notice_needed() && report.whole.is_none() && report.generation.is_none());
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
        assert!(!parked_dir(f.dir.path()).exists());
        assert!(read_notice_record(f.dir.path()).is_none());
        // The same start repeated before anything changed: still nothing lost (the watchdog sees the base only).
        drop(env);
        // The next start, with the converter answering: the edits are checked and kept.
        let env = env_for(&f, Fake::passing());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        let id = report.generation.expect("a new generation");
        assert_eq!(env.store.active_generation(), Some(id));
        let (_, kept, meta) = env.store.read_active().unwrap().unwrap();
        assert_eq!(kept, o);
        assert_eq!(meta.base_commit, NEW);
        assert!(!deferred_path(f.dir.path()).exists());
        let old = env
            .store
            .list()
            .into_iter()
            .find(|g| g.id == f.old_id)
            .unwrap();
        assert!(
            old.parked.is_some(),
            "replaced by the new one, as a normal reconcile does"
        );
    }

    #[tokio::test]
    async fn a_choice_made_in_settings_cancels_a_deferred_check() {
        let o = overlay_of(vec![("src/a.ts", edited(A0, A_EDIT))]);
        let f = fixture(
            &[("src/a.ts", A0)],
            o,
            &[("src/a.ts", A0)],
            crate::agent::INTERFACE_VERSION,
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

    #[test]
    fn parked_files_of_an_earlier_update_survive_the_next_one() {
        let root = tempfile::tempdir().unwrap();
        let file = |path: &str, text: &str| ParkedFile {
            path: path.into(),
            entry: OverlayEntry::New {
                bytes: text.as_bytes().to_vec(),
            },
            reason: "r".into(),
        };
        write_parked(root.path(), "build-one", &[file("src/a.ts", "first")]).unwrap();
        write_parked(root.path(), "build-two", &[file("src/b.ts", "second")]).unwrap();
        let top = parked_dir(root.path());
        assert_eq!(
            std::fs::read_to_string(top.join("build-one/src/a.ts")).unwrap(),
            "first"
        );
        assert_eq!(
            std::fs::read_to_string(top.join("build-two/src/b.ts")).unwrap(),
            "second"
        );
        assert!(top.join("build-one").join(WHY_FILE).is_file());
        // A rerun of the same build (a cut-off start) replaces only its own folder.
        write_parked(root.path(), "build-two", &[file("src/c.ts", "third")]).unwrap();
        assert!(!top.join("build-two/src/b.ts").exists());
        assert!(top.join("build-two/src/c.ts").is_file());
        assert!(top.join("build-one/src/a.ts").is_file());
        // A link the agent left in the place of the folder is replaced, never written through.
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::fs::remove_dir_all(top.join("build-one")).unwrap();
            std::os::unix::fs::symlink(outside.path(), top.join("build-one")).unwrap();
            write_parked(root.path(), "build-one", &[file("src/a.ts", "again")]).unwrap();
            assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
            assert!(top.join("build-one/src/a.ts").is_file());
        }
    }

    #[tokio::test]
    async fn a_stale_notice_record_is_withdrawn_when_nothing_is_parked() {
        let o = overlay_of(vec![("src/a.ts", edited(A0, A_EDIT))]);
        let f = fixture(
            &[("src/a.ts", A0)],
            o,
            &[("src/a.ts", A0)],
            crate::agent::INTERFACE_VERSION,
        );
        // An earlier, cut-off run owed an item for files that are not parked now.
        write_notice_record(
            f.dir.path(),
            &StartReport {
                parked: vec!["src/gone.ts".into()],
                ..Default::default()
            },
        )
        .unwrap();
        let env = env_for(&f, Fake::passing());
        let report = reconcile_with(&env).await.unwrap().unwrap();
        assert!(!report.notice_needed());
        assert!(read_notice_record(f.dir.path()).is_none());
        assert_eq!(
            reconcile_with(&env).await.unwrap(),
            None,
            "no spurious item at the next start"
        );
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
        };
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
        // An overlay on the base it was made against.
        write_base(
            dir.path(),
            OLD,
            crate::agent::INTERFACE_VERSION,
            &[("src/a.ts", A0)],
        );
        std::fs::write(
            dir.path().join("js/base").join(crate::resources::STAMP),
            super::super::source::BASE_SHA256,
        )
        .unwrap();
        let o = overlay_of(vec![("src/a.ts", edited(A0, A_EDIT))]);
        let id = store.install(&o, gen_meta(OLD)).unwrap();
        assert_eq!(reconcile_with(&env).await.unwrap(), None);
        assert_eq!(store.active_generation(), Some(id));
        assert_eq!(ev.calls(), 0);
    }
}

/// The same rules over the real pipeline: Rolldown in the converter, the engine, the smoke suite in a sandbox child.
#[cfg(all(test, feature = "test-hooks", feature = "convert-child"))]
mod pipeline_tests {
    use super::*;
    use crate::broker::SystemClock;
    use crate::convert::ChildRunner;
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

    use crate::jsbuild::source::BaseManifest;

    async fn reconcile_edit(path: &str, append: &str) -> (Reconciled, Option<StartReport>) {
        let Some(base) = dist_base_tree() else {
            panic!("no real tree")
        };
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(GenerationStore::open(dir.path()).unwrap());
        install_real_base(dir.path(), base, "oldcommit");
        let mut bytes = base.files[path].clone();
        bytes.extend_from_slice(append.as_bytes());
        let mut o = Overlay::default();
        o.files.insert(
            path.to_string(),
            OverlayEntry::Edited {
                bytes,
                base_hash: hex_sha256(&base.files[path]),
            },
        );
        store
            .install(
                &o,
                GenMeta {
                    base_commit: "oldcommit".into(),
                    commit: "oldcommit".into(),
                    interface: crate::agent::INTERFACE_VERSION,
                    created_ms: 1,
                    smoke: Default::default(),
                    snapshot_digest: "d".into(),
                    description: "edit".into(),
                },
            )
            .unwrap();
        // The APK update: the same source under a new build commit.
        let new_base = install_real_base(dir.path(), base, "newcommit");
        let env = ReconcileEnv {
            root: dir.path().to_path_buf(),
            store: store.clone(),
            evaluator: candidate_env(),
            clock: Arc::new(SystemClock),
        };
        let (_, overlay, meta) = store.read_active().unwrap().unwrap();
        let rec = reconcile(&env, &meta, &overlay, &new_base).await;
        let report = reconcile_with(&env).await.unwrap();
        (rec, report)
    }

    #[tokio::test]
    async fn a_kept_edit_passes_the_real_smoke_suite_and_becomes_the_new_generation() {
        let (rec, report) =
            reconcile_edit("src/interface-version.ts", "\n// kept across the update\n").await;
        assert_eq!(rec.outcome, Outcome::Applied, "{:?}", rec.parked);
        assert!(rec.candidate.as_ref().is_some_and(|c| c.passed));
        let report = report.unwrap();
        assert!(report.generation.is_some() && !report.notice_needed());
    }

    #[tokio::test]
    async fn a_kept_edit_that_does_not_start_parks_the_whole_overlay() {
        let (rec, report) = reconcile_edit(
            "src/interface-version.ts",
            "\nthrow new Error(\"broken on purpose\");\n",
        )
        .await;
        // The code's own failure (the edit does not compile): a missing sandbox binary or a converter timeout is `Deferred`,
        // never this.
        assert!(
            matches!(&rec.outcome, Outcome::WholeParked(why) if why.contains("did not compile")),
            "{:?}",
            rec.outcome
        );
        let report = report.unwrap();
        assert!(report.generation.is_none() && report.notice_needed());
        assert_eq!(report.parked, ["src/interface-version.ts"]);
    }
}
