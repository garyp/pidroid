//! Generations: each approved edit set is an [`Overlay`] stored as a numbered generation under
//! `<data>/js/overlay/`, which can be activated, rolled back to or parked.
//!
//! ```text
//! <data>/js/overlay/version      OVERLAY_VERSION
//! <data>/js/overlay/active       the active generation's id (absent: the base only)
//! <data>/js/overlay/<id>/meta.json    GenMeta
//! <data>/js/overlay/<id>/index.json   path -> kind and base hash (which entries are edits, new, deleted)
//! <data>/js/overlay/<id>/files/<path> the bytes of each edited or new file
//! <data>/js/overlay/<id>/parked       present once parked: the reason
//! <data>/js/overlay/<id>/pending      present while an install has not flipped `active` yet
//! ```
//!
//! An install writes the generation directory (with `pending`), syncs it, then replaces `active`
//! last and drops `pending`. A crash before the flip leaves `active` on the old id; [`open`]
//! sweeps the directory that carries `pending`. Another [`OVERLAY_VERSION`]
//! is refused with [`JsDirError::Incompatible`]'s text.
//!
//! [`open`]: GenerationStore::open

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::overlay::{check_path, Overlay, OverlayEntry};
use super::source::{open_js_dir, JsDirError};

/// The version of the layout under `<data>/js/overlay/`, stored in its `version` file. 3: a generation's `meta.json`
/// names the git commit it came from.
pub const OVERLAY_VERSION: u32 = 3;

const VERSION_FILE: &str = "version";
const ACTIVE_FILE: &str = "active";
const META_FILE: &str = "meta.json";
const INDEX_FILE: &str = "index.json";
const FILES_DIR: &str = "files";
const PARKED_FILE: &str = "parked";
const PENDING_FILE: &str = "pending";

/// One named smoke check and its outcome ([`super::candidate::SmokeStep`] is what the candidate suite reports).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmokeResult {
    pub name: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// What the smoke suite found for a generation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmokeResults {
    #[serde(default)]
    pub results: Vec<SmokeResult>,
}

impl SmokeResults {
    /// The record of a candidate's smoke suite: one result per step, in order.
    pub fn from_steps(steps: &[super::candidate::SmokeStep]) -> Self {
        Self {
            results: steps.iter().map(SmokeResult::from).collect(),
        }
    }

    /// Whether every step passed (and there was at least one).
    pub fn all_passed(&self) -> bool {
        !self.results.is_empty() && self.results.iter().all(|r| r.passed)
    }
}

impl From<&super::candidate::SmokeStep> for SmokeResult {
    fn from(s: &super::candidate::SmokeStep) -> Self {
        Self {
            name: s.name.to_string(),
            passed: s.ok,
            detail: (!s.detail.is_empty()).then(|| s.detail.clone()),
        }
    }
}

/// A generation's record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenMeta {
    /// The shipped commit the edits are against (`BaseManifest::repo_commit`).
    pub base_commit: String,
    /// The commit the edits came from, in Rust's source store (40 hex digits).
    pub commit: String,
    /// The runtime interface version the generation was built for.
    pub interface: u32,
    pub created_ms: u64,
    pub smoke: SmokeResults,
    /// The digest of the extension snapshot the generation was approved with.
    pub snapshot_digest: String,
    /// What the agent said the change was for, as the user saw it on the card (cleaned and cut). Settings lists it.
    pub description: String,
    /// The commits `base_commit..commit` holds, oldest first, with what the user approved for each. A change an app
    /// update dropped stays in the list. Empty in a record that does not have it. Design:
    /// `docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md` section 3.
    #[serde(default)]
    pub changes: Vec<Change>,
}

/// One change of a generation: where it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// The commit the version holds, in Rust's source store (40 hex digits); `None` when an app update dropped the
    /// change because the new shipped code already has it.
    pub commit: Option<String>,
    /// The commit the user last approved for this change.
    pub approved: String,
}

impl GenMeta {
    /// What the user approved for the change this record holds as `commit`; `commit` itself when it holds none.
    pub(super) fn approved_for(&self, commit: &str) -> String {
        self.changes
            .iter()
            .find(|c| c.commit.as_deref() == Some(commit))
            .map_or_else(|| commit.to_string(), |c| c.approved.clone())
    }
}

/// One row of [`GenerationStore::list`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenSummary {
    pub id: u64,
    pub meta: GenMeta,
    /// The reason it was parked, when it was.
    pub parked: Option<String>,
    pub active: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum IndexEntry {
    Edited { base_hash: String },
    New,
    Deleted { base_hash: String },
}

/// The generations on disk.
pub struct GenerationStore {
    root: PathBuf,
    /// Test-only: the next `install` stops after writing its directory, before the flip.
    #[cfg(any(test, feature = "test-hooks"))]
    fail_before_flip: Mutex<bool>,
    /// Test-only: clearing a `pending` marker fails.
    #[cfg(any(test, feature = "test-hooks"))]
    fail_marker_removal: Mutex<bool>,
    /// Test-only: writing a `parked` marker fails.
    #[cfg(any(test, feature = "test-hooks"))]
    fail_park: Mutex<bool>,
    /// Serializes writers.
    lock: Mutex<()>,
}

impl std::fmt::Debug for GenerationStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GenerationStore")
            .field("root", &self.root)
            .finish()
    }
}

fn io_err(what: &Path, e: io::Error) -> JsDirError {
    JsDirError::Io(format!("{}: {e}", what.display()))
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    io::Write::write_all(&mut f, bytes)?;
    f.sync_all()
}

/// Replaces `path` with `bytes`: a temp file, synced, renamed, the directory synced.
pub(super) fn replace_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    write_synced(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    crate::datadir::sync_dir(path.parent().unwrap_or(Path::new(".")))
}

/// Removes the `*.tmp` files directly inside generation directory `dir`.
fn sweep_temp_files(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "tmp") && path.is_file() {
            if let Err(e) = std::fs::remove_file(&path) {
                log::warn!(target: "pidroid::jsbuild", "sweeping {}: {e}", path.display());
            }
        }
    }
}

fn id_of(name: &std::ffi::OsStr) -> Option<u64> {
    let s = name.to_str()?;
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Canonical only: `01` is no generation id (a restore refuses it too), and must not list twice as `1`.
    s.parse().ok().filter(|n: &u64| n.to_string() == s)
}

impl GenerationStore {
    /// Opens (creating) `<root>/js/overlay`. Opens `<root>/js` first, so older JS data is refused;
    /// an overlay directory of another version, or with content and no version, is refused too.
    /// Sweeps what an interrupted install or write left.
    pub fn open(root: &Path) -> Result<Self, JsDirError> {
        let js = open_js_dir(root)?;
        let dir = js.join("overlay");
        std::fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
        let version = dir.join(VERSION_FILE);
        match std::fs::read_to_string(&version) {
            Ok(text) => {
                if text.trim().parse::<u32>().ok() != Some(OVERLAY_VERSION) {
                    return Err(JsDirError::Incompatible);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                for entry in std::fs::read_dir(&dir).map_err(|e| io_err(&dir, e))? {
                    let name = entry.map_err(|e| io_err(&dir, e))?.file_name();
                    if !name.to_string_lossy().ends_with(".tmp") {
                        return Err(JsDirError::Incompatible);
                    }
                }
                let tmp = dir.join("version.tmp");
                let write = || -> io::Result<()> {
                    write_synced(&tmp, OVERLAY_VERSION.to_string().as_bytes())?;
                    std::fs::rename(&tmp, &version)?;
                    crate::datadir::sync_dir(&dir)
                };
                write().map_err(|e| io_err(&version, e))?;
            }
            Err(e) => return Err(io_err(&version, e)),
        }
        let store = Self {
            root: dir,
            #[cfg(any(test, feature = "test-hooks"))]
            fail_before_flip: Mutex::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_marker_removal: Mutex::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_park: Mutex::new(false),
            lock: Mutex::new(()),
        };
        store.sweep();
        Ok(store)
    }

    /// A read-only handle on `<root>/js/overlay` for a reader that must not disturb a writer
    /// (the source-edit host functions): nothing is created or swept. `None` when there is no
    /// overlay directory or it is of another version; [`Self::active`] then reads nothing.
    pub fn peek(root: &Path) -> Option<Self> {
        let dir = root.join("js").join("overlay");
        let text = std::fs::read_to_string(dir.join(VERSION_FILE)).ok()?;
        if text.trim().parse::<u32>().ok() != Some(OVERLAY_VERSION) {
            return None;
        }
        Some(Self {
            root: dir,
            #[cfg(any(test, feature = "test-hooks"))]
            fail_before_flip: Mutex::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_marker_removal: Mutex::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_park: Mutex::new(false),
            lock: Mutex::new(()),
        })
    }

    /// [`Self::peek`], or a store with no generations when there is none (nothing is created): a reader that must ask
    /// [`Self::active_generation`] of an installation that has no overlay directory yet gets `None`.
    pub fn peek_or_empty(root: &Path) -> Self {
        Self::peek(root).unwrap_or_else(|| Self {
            // A directory nothing ever creates.
            root: root.join("js").join("overlay-absent"),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_before_flip: Mutex::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_marker_removal: Mutex::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_park: Mutex::new(false),
            lock: Mutex::new(()),
        })
    }

    /// Removes `*.tmp` entries and generation directories whose install never flipped `active`
    /// (the active one only loses its `pending` marker).
    fn sweep(&self) {
        let active = self.active_id();
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let r = if name.to_string_lossy().ends_with(".tmp") {
                if path.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                }
            } else if id_of(&name).is_some() && path.join(PENDING_FILE).exists() {
                if id_of(&name) == active {
                    std::fs::remove_file(path.join(PENDING_FILE))
                } else {
                    std::fs::remove_dir_all(&path)
                }
            } else if id_of(&name).is_some() && path.is_dir() {
                // The temp file of a write that a crash cut short (`parked.tmp`): never part of the generation.
                sweep_temp_files(&path);
                Ok(())
            } else {
                Ok(())
            };
            if let Err(e) = r {
                log::warn!(target: "pidroid::jsbuild", "sweeping {}: {e}", path.display());
            }
        }
        let _ = crate::datadir::sync_dir(&self.root);
    }

    fn gen_dir(&self, id: u64) -> PathBuf {
        self.root.join(id.to_string())
    }

    fn ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| id_of(&e.file_name()))
            .collect();
        ids.sort_unstable();
        ids
    }

    /// What `active` names, whether or not that generation is parked or even still there.
    fn named_active(&self) -> Option<u64> {
        let text = std::fs::read_to_string(self.root.join(ACTIVE_FILE)).ok()?;
        text.trim().parse().ok()
    }

    /// The active generation: what `active` names, unless that generation is parked. A parked generation is never booted,
    /// whatever `active` says (a crash between a fall-back's two steps must not bring it back).
    fn active_id(&self) -> Option<u64> {
        let id = self.named_active()?;
        (!self.gen_dir(id).join(PARKED_FILE).exists()).then_some(id)
    }

    /// Stores `overlay` as a new generation and makes it the active one. The overlay should have
    /// passed [`Overlay::validate`]; paths are checked again here, as they become file names.
    pub fn install(&self, overlay: &Overlay, meta: GenMeta) -> io::Result<u64> {
        for path in overlay.files.keys() {
            check_path(path)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
        }
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let id = self.ids().last().map_or(1, |n| n + 1);
        let dir = self.gen_dir(id);
        let written = || -> io::Result<()> {
            std::fs::create_dir(&dir)?;
            write_synced(&dir.join(PENDING_FILE), b"")?;
            let mut index = BTreeMap::new();
            for (path, entry) in &overlay.files {
                let bytes = match entry {
                    OverlayEntry::Edited { bytes, base_hash } => {
                        index.insert(
                            path.clone(),
                            IndexEntry::Edited {
                                base_hash: base_hash.clone(),
                            },
                        );
                        Some(bytes)
                    }
                    OverlayEntry::New { bytes } => {
                        index.insert(path.clone(), IndexEntry::New);
                        Some(bytes)
                    }
                    OverlayEntry::Deleted { base_hash } => {
                        index.insert(
                            path.clone(),
                            IndexEntry::Deleted {
                                base_hash: base_hash.clone(),
                            },
                        );
                        None
                    }
                };
                if let Some(bytes) = bytes {
                    let target = dir.join(FILES_DIR).join(path);
                    let parent = target.parent().expect("a path under files/");
                    std::fs::create_dir_all(parent)?;
                    write_synced(&target, bytes)?;
                }
            }
            write_synced(
                &dir.join(INDEX_FILE),
                &serde_json::to_vec(&index).map_err(io::Error::other)?,
            )?;
            write_synced(
                &dir.join(META_FILE),
                &serde_json::to_vec_pretty(&meta).map_err(io::Error::other)?,
            )?;
            sync_tree(&dir)?;
            crate::datadir::sync_dir(&self.root)
        };
        if let Err(e) = written() {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        if std::mem::take(
            &mut *self
                .fail_before_flip
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        ) {
            return Err(io::Error::other("simulated crash before the flip"));
        }
        // The flip, last.
        let previous = std::fs::read(self.root.join(ACTIVE_FILE)).ok();
        replace_atomic(&self.root.join(ACTIVE_FILE), id.to_string().as_bytes())?;
        // The install is complete only once the marker is gone durably: a marker that could
        // come back after a crash would let `open` sweep a generation `list` keeps. If it cannot
        // be cleared, the flip is undone and the install reports the error (the directory is
        // still marked, so `open` sweeps it). If the undo fails too, `active` names the
        // generation, which the sweep never removes, and `activate` clears the marker before
        // switching away from it.
        if let Err(e) = self.clear_pending(id) {
            let undo = match &previous {
                Some(p) => replace_atomic(&self.root.join(ACTIVE_FILE), p),
                None => std::fs::remove_file(self.root.join(ACTIVE_FILE))
                    .and_then(|()| crate::datadir::sync_dir(&self.root)),
            };
            if let Err(u) = undo {
                log::warn!(target: "pidroid::jsbuild", "undoing the flip to generation {id}: {u}");
            }
            return Err(e);
        }
        Ok(id)
    }

    /// Removes generation `id`'s `pending` marker (absent is fine) and syncs its directory.
    fn clear_pending(&self, id: u64) -> io::Result<()> {
        #[cfg(any(test, feature = "test-hooks"))]
        if *self
            .fail_marker_removal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
        {
            return Err(io::Error::other("simulated marker removal failure"));
        }
        let dir = self.gen_dir(id);
        match std::fs::remove_file(dir.join(PENDING_FILE)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        crate::datadir::sync_dir(&dir)
    }

    pub(crate) fn read_generation(&self, id: u64) -> io::Result<(Overlay, GenMeta)> {
        let dir = self.gen_dir(id);
        let meta: GenMeta = serde_json::from_slice(&std::fs::read(dir.join(META_FILE))?)
            .map_err(|e| invalid(format!("generation {id} meta: {e}")))?;
        let index: BTreeMap<String, IndexEntry> =
            serde_json::from_slice(&std::fs::read(dir.join(INDEX_FILE))?)
                .map_err(|e| invalid(format!("generation {id} index: {e}")))?;
        let mut files = BTreeMap::new();
        for (path, entry) in index {
            check_path(&path).map_err(|e| invalid(e.to_string()))?;
            let read = || std::fs::read(dir.join(FILES_DIR).join(&path));
            let entry = match entry {
                IndexEntry::Edited { base_hash } => OverlayEntry::Edited {
                    bytes: read()?,
                    base_hash,
                },
                IndexEntry::New => OverlayEntry::New { bytes: read()? },
                IndexEntry::Deleted { base_hash } => OverlayEntry::Deleted { base_hash },
            };
            files.insert(path, entry);
        }
        Ok((Overlay { files }, meta))
    }

    /// The id of the active generation, `None` when the base only is active.
    pub fn active_generation(&self) -> Option<u64> {
        self.active_id()
    }

    /// As [`Self::active`], but an active generation that cannot be read is an error, not "the
    /// base only": a caller that builds on the active generation must not silently drop it.
    pub fn read_active(&self) -> io::Result<Option<(u64, Overlay, GenMeta)>> {
        match self.active_id() {
            None => Ok(None),
            Some(id) => self.read_generation(id).map(|(o, m)| Some((id, o, m))),
        }
    }

    /// The active generation; None when the base only is active (or the active one is unreadable,
    /// which is logged).
    pub fn active(&self) -> Option<(u64, Overlay, GenMeta)> {
        let id = self.active_id()?;
        match self.read_generation(id) {
            Ok((overlay, meta)) => Some((id, overlay, meta)),
            Err(e) => {
                log::warn!(target: "pidroid::jsbuild", "active generation {id} is unreadable: {e}; using the base");
                None
            }
        }
    }

    /// Every generation, oldest first, parked ones marked.
    pub fn list(&self) -> Vec<GenSummary> {
        let active = self.active_id();
        self.ids()
            .into_iter()
            .filter_map(|id| {
                let dir = self.gen_dir(id);
                if dir.join(PENDING_FILE).exists() && Some(id) != active {
                    return None;
                }
                let meta =
                    serde_json::from_slice(&std::fs::read(dir.join(META_FILE)).ok()?).ok()?;
                let parked = std::fs::read_to_string(dir.join(PARKED_FILE)).ok();
                Some(GenSummary {
                    id,
                    meta,
                    parked,
                    active: Some(id) == active,
                })
            })
            .collect()
    }

    /// Makes generation `id` the active one; `None` means the base only. A missing or parked
    /// generation is refused.
    pub fn activate(&self, id: Option<u64>) -> io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        // Never switch away from a generation whose `pending` marker could still come back.
        // The active generation's directory may be gone (a damaged data directory): switching away from it, to the
        // base or to another generation, must still work, so a missing directory is not an error here.
        if let Some(current) = self.active_id() {
            if id != Some(current) {
                match self.clear_pending(current) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    r => r?,
                }
            }
        }
        match id {
            Some(id) => {
                let dir = self.gen_dir(id);
                if !dir.join(META_FILE).is_file()
                    || dir.join(PENDING_FILE).exists() && self.active_id() != Some(id)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("no generation {id}"),
                    ));
                }
                if dir.join(PARKED_FILE).exists() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("generation {id} is parked"),
                    ));
                }
                replace_atomic(&self.root.join(ACTIVE_FILE), id.to_string().as_bytes())
            }
            None => {
                match std::fs::remove_file(self.root.join(ACTIVE_FILE)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
                crate::datadir::sync_dir(&self.root)
            }
        }
    }

    /// Marks generation `id` parked (kept, listed, never activated) with `reason`. It does not
    /// change which generation is active; the caller activates another.
    pub fn park(&self, id: u64, reason: &str) -> io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.park_locked(id, reason)
    }

    fn park_locked(&self, id: u64, reason: &str) -> io::Result<()> {
        #[cfg(any(test, feature = "test-hooks"))]
        if *self.fail_park.lock().unwrap_or_else(|e| e.into_inner()) {
            return Err(io::Error::other("simulated park failure"));
        }
        let dir = self.gen_dir(id);
        if !dir.join(META_FILE).is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no generation {id}"),
            ));
        }
        replace_atomic(&dir.join(PARKED_FILE), reason.as_bytes())
    }

    /// Makes set-aside generation `id` the active one and takes its `parked` marker away, in that order: `active`
    /// naming a parked generation runs the base alone ([`Self::active_id`]), so a write that fails or a crash between
    /// the two leaves it set aside with its reason.
    pub(crate) fn unpark_and_activate(&self, id: u64) -> io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let dir = self.gen_dir(id);
        if !dir.join(META_FILE).is_file() || dir.join(PENDING_FILE).exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no generation {id}"),
            ));
        }
        if let Some(current) = self.active_id().filter(|c| *c != id) {
            match self.clear_pending(current) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                r => r?,
            }
        }
        replace_atomic(&self.root.join(ACTIVE_FILE), id.to_string().as_bytes())?;
        match std::fs::remove_file(dir.join(PARKED_FILE)) {
            Ok(()) => crate::datadir::sync_dir(&dir),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// The boot watchdog's fall-back: generation `id` stops being the active one (the base alone runs) and is then parked
    /// with `reason`. It must work on a damaged data directory, so unlike [`Self::activate`] it never reads the
    /// generation's directory first: `active` is removed outright, and a generation whose directory is gone or half
    /// written (nothing to mark) is just left. `active` goes first, so a crash between the steps leaves the base running,
    /// never a parked generation active. Does nothing to `active` when it names another generation.
    pub(crate) fn fall_back_to_base(&self, id: u64, reason: &str) -> io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.named_active() == Some(id) {
            match std::fs::remove_file(self.root.join(ACTIVE_FILE)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            crate::datadir::sync_dir(&self.root)?;
        }
        match self.park_locked(id, reason) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    /// `<data>/js/overlay`, where a backup reads and a restore replaces the generations.
    pub(crate) fn dir(&self) -> &Path {
        &self.root
    }

    /// Generation `id`'s directory.
    pub(crate) fn generation_dir(&self, id: u64) -> PathBuf {
        self.gen_dir(id)
    }

    /// What a backup carries: every generation [`Self::list`] shows (parked ones too, with their
    /// `parked` marker; a half-installed one is not shown), and which one is active. Each is read whole and checked
    /// against the overlay size caps, so a backup is never cut to fit: one over a cap refuses the export.
    pub(crate) fn for_backup(&self) -> Result<BackupSet, BackupError> {
        let list = self.list();
        for g in &list {
            let (overlay, _) = self.read_generation(g.id).map_err(BackupError::Io)?;
            overlay.check_caps().map_err(|e| BackupError::TooLarge {
                generation: g.id,
                why: e.to_string(),
            })?;
        }
        Ok(BackupSet {
            active: list.iter().find(|g| g.active).map(|g| g.id),
            ids: list.iter().map(|g| g.id).collect(),
        })
    }

    /// Checks the overlay a backup brought, unpacked at `<root>/js/overlay`, as untrusted input: the layout version,
    /// that every generation reads (its paths, its files exactly the index's, the overlay caps) and that `active`
    /// names a generation that is not parked. Nothing is compared with a base: that is reconciliation's job at the
    /// next start. An absent directory is fine (the backup had no edits).
    pub(crate) fn check_archived(root: &Path) -> Result<(), String> {
        let dir = root.join("js").join("overlay");
        let mut names = Vec::new();
        match std::fs::read_dir(&dir) {
            Ok(entries) => {
                for e in entries {
                    names.push(e.map_err(|e| e.to_string())?.file_name());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        }
        if names.is_empty() {
            return Ok(());
        }
        let store = match Self::peek(root) {
            Some(s) => s,
            None => return Err("js/overlay: no version, or one this build does not read".into()),
        };
        let mut ids = Vec::new();
        for name in &names {
            match name.to_str() {
                Some(VERSION_FILE | ACTIVE_FILE) => {}
                _ => match id_of(name) {
                    Some(id) => ids.push(id),
                    None => return Err(format!("js/overlay: unexpected entry {name:?}")),
                },
            }
        }
        for &id in &ids {
            let gdir = store.gen_dir(id);
            let (overlay, _) = store
                .read_generation(id)
                .map_err(|e| format!("js/overlay/{id}: {e}"))?;
            overlay
                .check_caps()
                .map_err(|e| format!("js/overlay/{id}: {e}"))?;
            let mut on_disk = Vec::new();
            list_files(&gdir.join(FILES_DIR), "", &mut on_disk)
                .map_err(|e| format!("js/overlay/{id}: {e}"))?;
            on_disk.sort();
            let wanted: Vec<&String> = overlay
                .files
                .iter()
                .filter(|(_, e)| !matches!(e, OverlayEntry::Deleted { .. }))
                .map(|(p, _)| p)
                .collect();
            if on_disk.iter().ne(wanted) {
                return Err(format!(
                    "js/overlay/{id}: its files are not the ones its index lists"
                ));
            }
            for f in std::fs::read_dir(&gdir).map_err(|e| e.to_string())? {
                let f = f.map_err(|e| e.to_string())?.file_name();
                if !matches!(
                    f.to_str(),
                    Some(META_FILE | INDEX_FILE | FILES_DIR | PARKED_FILE)
                ) {
                    return Err(format!("js/overlay/{id}: unexpected entry {f:?}"));
                }
            }
            if gdir.join(PARKED_FILE).exists()
                && std::fs::read_to_string(gdir.join(PARKED_FILE)).is_err()
            {
                return Err(format!("js/overlay/{id}: the parked reason is not text"));
            }
        }
        match std::fs::read_to_string(dir.join(ACTIVE_FILE)) {
            Ok(text) => {
                let id: u64 = text
                    .trim()
                    .parse()
                    .map_err(|_| "js/overlay/active: not a generation id".to_string())?;
                if !ids.contains(&id) || store.gen_dir(id).join(PARKED_FILE).exists() {
                    return Err(format!(
                        "js/overlay/active: generation {id} is missing or parked"
                    ));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("js/overlay/active: {e}")),
        }
        Ok(())
    }

    /// Test-only: the next `install` writes its directory and then fails, before the flip (a crash).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn fail_next_install_before_flip(&self) {
        *self
            .fail_before_flip
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = true;
    }

    /// Test-only: clearing a `pending` marker fails from now on (or works again).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn fail_marker_removal(&self, fail: bool) {
        *self
            .fail_marker_removal
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = fail;
    }

    /// Test-only: writing a `parked` marker fails from now on (or works again).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn fail_park(&self, fail: bool) {
        *self.fail_park.lock().unwrap_or_else(|e| e.into_inner()) = fail;
    }

    /// Test-only: the store's directory.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// The generations a backup carries ([`GenerationStore::for_backup`]).
pub(crate) struct BackupSet {
    /// Oldest first, parked ones included.
    pub ids: Vec<u64>,
    /// The active generation, when there is one.
    pub active: Option<u64>,
}

/// Why [`GenerationStore::for_backup`] refused.
#[derive(Debug)]
pub(crate) enum BackupError {
    Io(io::Error),
    /// A generation is over the overlay caps.
    TooLarge {
        generation: u64,
        why: String,
    },
}

/// Every regular file under `dir`, as `/`-joined paths below it (symlinks and other types are not listed). A missing
/// `dir` holds nothing.
fn list_files(dir: &Path, prefix: &str, out: &mut Vec<String>) -> io::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for e in entries {
        let e = e?;
        let name = e
            .file_name()
            .into_string()
            .map_err(|_| invalid("a file name that is not UTF-8"))?;
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let t = e.file_type()?;
        if t.is_dir() {
            list_files(&e.path(), &rel, out)?;
        } else if t.is_file() {
            out.push(rel);
        }
    }
    Ok(())
}

/// Syncs every directory under `dir` (and `dir`), so the files written in them are findable.
fn sync_tree(dir: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            sync_tree(&entry.path())?;
        }
    }
    crate::datadir::sync_dir(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(tag: &str) -> GenMeta {
        GenMeta {
            base_commit: "abc".into(),
            commit: "abc".into(),
            interface: 3,
            created_ms: 1234,
            smoke: SmokeResults {
                results: vec![SmokeResult {
                    name: "boot".into(),
                    passed: true,
                    detail: Some(tag.into()),
                }],
            },
            snapshot_digest: format!("digest-{tag}"),
            description: format!("change {tag}"),
            changes: Vec::new(),
        }
    }

    #[test]
    fn a_record_without_changes_reads_as_empty() {
        let mut json = serde_json::to_value(meta("x")).unwrap();
        json.as_object_mut().unwrap().remove("changes");
        let read: GenMeta = serde_json::from_value(json).unwrap();
        assert_eq!(read, meta("x"));
        assert!(read.changes.is_empty());
    }

    fn overlay(tag: &str) -> Overlay {
        let mut o = Overlay::default();
        o.files.insert(
            "src/lib/a.ts".into(),
            OverlayEntry::Edited {
                bytes: tag.as_bytes().to_vec(),
                base_hash: "h1".into(),
            },
        );
        o.files.insert(
            "src/new.d.ts".into(),
            OverlayEntry::New {
                bytes: b"declare const x: 1;".to_vec(),
            },
        );
        o.files.insert(
            "src/gone.ts".into(),
            OverlayEntry::Deleted {
                base_hash: "h2".into(),
            },
        );
        o
    }

    #[test]
    fn install_round_trips_and_activates() {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        assert!(store.active().is_none());
        let id = store.install(&overlay("one"), meta("one")).unwrap();
        assert_eq!(id, 1);
        let (aid, o, m) = store.active().unwrap();
        assert_eq!((aid, o, m), (1, overlay("one"), meta("one")));
        assert!(!store.root().join("1/pending").exists());
        // It survives a reopen.
        let again = GenerationStore::open(root.path()).unwrap();
        assert_eq!(again.active().unwrap().0, 1);
        assert_eq!(again.install(&overlay("two"), meta("two")).unwrap(), 2);
    }

    #[test]
    fn install_flips_active_last() {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        store.install(&overlay("one"), meta("one")).unwrap();
        store.fail_next_install_before_flip();
        assert!(store.install(&overlay("two"), meta("two")).is_err());
        // The new directory is written, and `active` is still the old id.
        assert!(store.root().join("2/meta.json").is_file());
        assert_eq!(store.active().unwrap().0, 1);
        // A restart sweeps the orphan; the old generation is intact and the id is reusable.
        let store = GenerationStore::open(root.path()).unwrap();
        assert!(!store.root().join("2").exists());
        assert_eq!(store.active().unwrap().0, 1);
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.install(&overlay("three"), meta("three")).unwrap(), 2);
        assert_eq!(store.active().unwrap().1, overlay("three"));
    }

    #[test]
    fn marker_removal_failure_never_leaves_a_sweepable_kept_generation() {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        store.install(&overlay("one"), meta("one")).unwrap();
        store.fail_marker_removal(true);
        // The install does not report success, and `active` is back on the old id.
        assert!(store.install(&overlay("two"), meta("two")).is_err());
        assert_eq!(store.active().unwrap().0, 1);
        store.fail_marker_removal(false);
        // The unfinished generation is still marked, so it is not listed and `open` sweeps it.
        assert_eq!(store.list().len(), 1);
        let store = GenerationStore::open(root.path()).unwrap();
        assert!(!store.root().join("2").exists());
        assert_eq!(store.active().unwrap().0, 1);
        // A marker left on the active generation (as if the removal never reached the disk) is
        // cleared before switching away, so the generation survives the next open.
        store.install(&overlay("three"), meta("three")).unwrap();
        std::fs::write(store.root().join("2/pending"), b"").unwrap();
        store.activate(Some(1)).unwrap();
        assert!(!store.root().join("2/pending").exists());
        let store = GenerationStore::open(root.path()).unwrap();
        assert_eq!(
            store.list().iter().map(|g| g.id).collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn activate_none_means_base_only() {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        store.install(&overlay("one"), meta("one")).unwrap();
        store.activate(None).unwrap();
        assert!(!store.root().join("active").exists());
        assert!(store.active().is_none());
        assert!(GenerationStore::open(root.path())
            .unwrap()
            .active()
            .is_none());
        // Nothing is lost: it can be activated again. Unknown ids are refused.
        store.activate(Some(1)).unwrap();
        assert_eq!(store.active().unwrap().0, 1);
        assert_eq!(
            store.activate(Some(9)).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        store.activate(None).unwrap();
        store.activate(None).unwrap();
    }

    /// Rolling back must work when `active` names a directory that is gone (a damaged data directory), to the base and
    /// to another generation alike.
    #[test]
    fn activate_works_when_the_active_directory_is_missing() {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        store.install(&overlay("one"), meta("one")).unwrap();
        store.install(&overlay("two"), meta("two")).unwrap();
        std::fs::remove_dir_all(store.root().join("2")).unwrap();
        assert_eq!(store.active_generation(), Some(2));
        assert!(store.read_active().is_err());
        store.activate(Some(1)).unwrap();
        assert_eq!(store.active().unwrap().0, 1);
        std::fs::remove_dir_all(store.root().join("1")).unwrap();
        store.activate(None).unwrap();
        assert_eq!(store.active_generation(), None);
        assert!(store.list().is_empty());
    }

    #[test]
    fn list_keeps_all_generations_and_marks_parked() {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        for t in ["one", "two", "three"] {
            store.install(&overlay(t), meta(t)).unwrap();
        }
        store.park(2, "smoke failed").unwrap();
        store.activate(Some(1)).unwrap();
        let list = store.list();
        assert_eq!(list.iter().map(|g| g.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(
            list.iter().map(|g| g.parked.clone()).collect::<Vec<_>>(),
            [None, Some("smoke failed".into()), None]
        );
        assert_eq!(
            list.iter().map(|g| g.active).collect::<Vec<_>>(),
            [true, false, false]
        );
        assert_eq!(list[1].meta, meta("two"));
        // A parked generation is not activated, and the record survives a reopen.
        assert_eq!(
            store.activate(Some(2)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(GenerationStore::open(root.path()).unwrap().list().len(), 3);
        assert_eq!(
            store.park(7, "x").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn install_refuses_unsafe_paths() {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        let mut o = Overlay::default();
        o.files.insert(
            "src/../../escape.ts".into(),
            OverlayEntry::New { bytes: vec![] },
        );
        assert_eq!(
            store.install(&o, meta("x")).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(store.list().is_empty());
    }

    #[test]
    fn older_overlay_layout_is_refused() {
        let root = tempfile::tempdir().unwrap();
        GenerationStore::open(root.path()).unwrap();
        let dir = root.path().join("js/overlay");
        assert_eq!(
            std::fs::read_to_string(dir.join("version")).unwrap(),
            OVERLAY_VERSION.to_string()
        );
        std::fs::write(dir.join("version"), "0").unwrap();
        let err = GenerationStore::open(root.path()).unwrap_err();
        assert!(matches!(err, JsDirError::Incompatible));
        assert_eq!(
            err.to_string(),
            "PiDroid's JavaScript data is from an incompatible build. Delete the app's data directory and start again."
        );
        // Nothing was written or deleted.
        assert_eq!(std::fs::read_to_string(dir.join("version")).unwrap(), "0");
        // Content with no version is not ours either.
        std::fs::remove_file(dir.join("version")).unwrap();
        std::fs::create_dir(dir.join("1")).unwrap();
        assert!(matches!(
            GenerationStore::open(root.path()),
            Err(JsDirError::Incompatible)
        ));
        assert!(dir.join("1").exists());
    }
}
