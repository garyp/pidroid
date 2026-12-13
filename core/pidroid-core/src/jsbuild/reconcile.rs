//! APK-update reconciliation (Phase 7 Task 16): on the first start after an APK update brings a new base, the active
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
//! 2. the kept files as a new generation, whose `base_commit` is the new base's build commit (R8: a kept file's base
//!    hash is unchanged, so its base content is the same at both commits), and the active one
//!    ([`GenerationStore::install`]: the generation is written and synced, then `active` is flipped, last);
//! 3. the old generation, parked.
//!
//! A cut before the flip leaves the old generation active on its old base commit, so the next start does it all again
//! (the unflipped directory is swept by [`GenerationStore::open`]); a cut after the flip finds the new generation active
//! on the new base, and nothing is left to do but the item. The old generation is parked last, so it is never parked
//! while it is the only thing the user has.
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
use super::proposal::{DraftSet, StagedSource};
use super::source::{install_base, BaseTree};
use crate::broker::Clock;

/// Where parked edits stay readable for the agent, under the workspace mount.
pub const PARKED_DIR: &str = "/workspace/src-parked";
/// The file in [`PARKED_DIR`] that says why each file is there.
pub const WHY_FILE: &str = "PARKED.md";
/// Most paths a notice names.
const NOTICE_PATHS: usize = 20;
/// The notice record: the Inbox item reconciliation owes, until it is filed.
const NOTICE_FILE: &str = "reconcile-notice.json";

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
        Err(why) => {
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

/// The evaluation of `kept` on `new_base`: the passing report, or the failure in plain words.
async fn evaluate_kept(
    env: &ReconcileEnv,
    old: &GenMeta,
    kept: &Overlay,
    new_base: &BaseTree,
) -> Result<CandidateReport, String> {
    let base_tree = new_base
        .load_tree()
        .map_err(|e| format!("PiDroid could not read its new code to check your edits: {e}"))?;
    let drafts = DraftSet {
        overlay: kept.clone(),
        digest: kept.digest(),
    };
    // Built on the generation that is active now (the old one), against the new base: what `is_current` asks.
    let staged = StagedSource {
        description: old.description.clone(),
        drafts: Arc::new(drafts),
        based_on: env.store.active_generation(),
        base_commit: new_base.manifest.build_commit.clone(),
    };
    let report = env
        .evaluator
        .evaluate(
            &staged,
            &env.store,
            &new_base.manifest.build_commit,
            &base_tree,
        )
        .await;
    if report.passed {
        Ok(report)
    } else {
        let text = report
            .failure_text()
            .unwrap_or_else(|| "the check did not pass".to_string());
        Err(cut_chars(&text, 300))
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
        let Some((id, overlay, meta)) = store.read_active()? else {
            return Ok(Prep::Nothing);
        };
        let base = install_base(&root)?;
        let fits = meta.base_commit == base.manifest.build_commit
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
            Outcome::Applied => None,
        },
        generation: None,
    };
    // 1. What the agent can read, and the item that is owed.
    if !rec.parked.is_empty() {
        write_parked(root, &rec.parked)?;
        write_notice_record(root, &report)?;
    }
    if rec.kept.files.is_empty() {
        // Nothing of the overlay runs on the new base: the old generation is set aside, and the original code boots.
        let why = match &rec.outcome {
            Outcome::WholeParked(why) => format!("it did not fit the updated PiDroid: {why}"),
            Outcome::Applied if rec.parked.is_empty() => {
                "all of its changes are now part of PiDroid".to_string()
            }
            Outcome::Applied => "none of its edits fit the updated PiDroid".to_string(),
        };
        store.park(old_id, &cut_chars(&why, 200))?;
        return Ok(report);
    }
    // 2. The kept files, as a new generation made against the new base.
    let base_tree = base.load_tree()?;
    let tree = rec
        .kept
        .apply(&base_tree)
        .map_err(|e| std::io::Error::other(format!("the kept edits do not apply: {e}")))?;
    if let Some(candidate) = &rec.candidate {
        cache_build(root, base, &base_tree, &tree, candidate);
    }
    let meta = GenMeta {
        base_commit: base.manifest.build_commit.clone(),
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
        interface: base.manifest.interface_version,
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

/// Writes the parked files as drafts the agent can read: `<path>` with its content, `<path>.deleted` (empty) for a
/// deletion, and [`WHY_FILE`]. The directory is replaced whole (a stale one, whatever it holds or links to, is removed
/// first, never written into), through a temp directory, so a cut-off write leaves nothing half done.
fn write_parked(root: &Path, parked: &[ParkedFile]) -> std::io::Result<()> {
    let dir = parked_dir(root);
    let parent = dir.parent().expect("a directory under the workspace");
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join("src-parked.tmp");
    if std::fs::symlink_metadata(&tmp).is_ok() {
        std::fs::remove_dir_all(&tmp)?;
    }
    std::fs::create_dir(&tmp)?;
    let mut why = String::from(
        "# Edits parked by a PiDroid update\n\n\
         PiDroid was updated, and these edits of yours no longer fit the new code. To put one back, call edit_source on \
         the same path, make the change again on the current file (using the copy here), and call propose_source_change. \
         A file named `<path>.deleted` marks a file you had deleted.\n\n",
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
    if std::fs::symlink_metadata(&dir).is_ok() {
        let gone = std::fs::symlink_metadata(&dir)?;
        if gone.is_dir() {
            std::fs::remove_dir_all(&dir)?;
        } else {
            std::fs::remove_file(&dir)?;
        }
    }
    std::fs::rename(&tmp, &dir)?;
    crate::datadir::sync_dir(parent)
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
        fail_if: Box<dyn Fn(&Overlay) -> bool + Send + Sync>,
    }

    impl Fake {
        fn passing() -> Arc<Self> {
            Self::failing_when(|_| false)
        }

        fn failing_when(f: impl Fn(&Overlay) -> bool + Send + Sync + 'static) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                fail_if: Box::new(f),
            })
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
            let o = &staged.drafts.overlay;
            self.seen
                .lock()
                .unwrap()
                .push(o.files.keys().cloned().collect());
            if (self.fail_if)(o) {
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
        // The new generation: only the kept file, stamped with the new base (R8), and a later proposal is current on it.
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
            drafts: Arc::new(DraftSet {
                overlay: overlay.clone(),
                digest: overlay.digest(),
            }),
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
        let dir = parked_dir(f.dir.path());
        assert_eq!(
            std::fs::read_to_string(dir.join("src/a.ts")).unwrap(),
            A_EDIT
        );
        assert_eq!(std::fs::read(dir.join("src/gone.ts.deleted")).unwrap(), b"");
        let why = std::fs::read_to_string(dir.join(WHY_FILE)).unwrap();
        assert!(
            why.contains("src/a.ts") && why.contains("edit_source"),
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
        assert!(
            matches!(rec.outcome, Outcome::WholeParked(_)),
            "{:?}",
            rec.outcome
        );
        let report = report.unwrap();
        assert!(report.generation.is_none() && report.notice_needed());
        assert_eq!(report.parked, ["src/interface-version.ts"]);
    }
}
