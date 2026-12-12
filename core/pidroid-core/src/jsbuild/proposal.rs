//! The agent's two source-editing host functions (Phase 7 Task 11): `source_edit` copies a file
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
//! build: Task 14 boots from a generation, and these read the same two places.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pidroid_bundle::Tree;
use serde::Deserialize;
use serde_json::{json, Value};

use super::generations::GenerationStore;
use super::overlay::{check_path, hex_sha256, Overlay, OverlayEntry, OverlayError, MAX_FILES, MAX_FILE_BYTES, MAX_TOTAL_BYTES};
use super::source::BaseManifest;
use crate::broker::capability::FsOp;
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
        self.digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
    }
}

/// One source proposal, snapshotted and waiting for the build and the user (Tasks 12-14).
#[derive(Clone, Debug)]
pub struct StagedSource {
    pub description: String,
    pub drafts: Arc<DraftSet>,
}

/// The staged source proposal. One at a time: a new proposal replaces the old one.
#[derive(Default)]
pub struct SourceProposals {
    staged: Mutex<Option<StagedSource>>,
}

impl SourceProposals {
    pub fn stage(&self, s: StagedSource) {
        *self.staged.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
    }

    pub fn current(&self) -> Option<StagedSource> {
        self.staged.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn clear(&self) {
        *self.staged.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
    for (path, bytes) in effective.files.iter().filter(|(p, _)| p.starts_with("src/")) {
        match base.files.get(path) {
            None => {
                out.insert(path.clone(), OverlayEntry::New { bytes: bytes.clone() });
            }
            Some(h) if *h != hex_sha256(bytes) => {
                out.insert(path.clone(), OverlayEntry::Edited { bytes: bytes.clone(), base_hash: h.clone() });
            }
            Some(_) => {}
        }
    }
    for (path, h) in base.files.iter().filter(|(p, _)| p.starts_with("src/")) {
        if !effective.files.contains_key(path) {
            out.insert(path.clone(), OverlayEntry::Deleted { base_hash: h.clone() });
        }
    }
    out
}

/// Reads the drafts directory once and turns it into a [`DraftSet`] against `effective` (the
/// current source) and `base` (the installed base's manifest). Authorizes reading
/// `/workspace/src-drafts` as [`snapshot_drafts_for`] does for a tool call, without one.
pub fn snapshot_drafts(vfs: &Vfs, effective: &Tree, base: &BaseManifest) -> Result<DraftSet, String> {
    snapshot_drafts_for(vfs, None, effective, base)
}

/// [`snapshot_drafts`] for tool call `call` (its lease counts toward the read).
pub(crate) fn snapshot_drafts_for(
    vfs: &Vfs,
    call: Option<&str>,
    effective: &Tree,
    base: &BaseManifest,
) -> Result<DraftSet, String> {
    let resolved = vfs.resolve(DRAFTS, FsOp::Read, call).map_err(|e| e.message)?;
    let disk = resolved.disk().map_err(|e| e.message)?;
    snapshot_dir(disk, effective, base)
}

/// [`snapshot_drafts`] over the directory itself.
pub(crate) fn snapshot_dir(dir: &Path, effective: &Tree, base: &BaseManifest) -> Result<DraftSet, String> {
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
                return Err(format!("{target}: has a draft and a {DELETED_SUFFIX} marker; keep one"));
            }
            if !effective.files.contains_key(target) {
                return Err(format!("{target}: cannot be deleted, it is not a file of the current source"));
            }
            changed = true;
            match base.files.get(target) {
                Some(h) => {
                    entries.insert(target.to_string(), OverlayEntry::Deleted { base_hash: h.clone() });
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
                entries.insert(rel.clone(), OverlayEntry::Edited { bytes: bytes.clone(), base_hash: h.clone() });
            }
            None => {
                entries.insert(rel.clone(), OverlayEntry::New { bytes: bytes.clone() });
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
}

pub(crate) fn load_effective(root: &Path) -> Result<Effective, String> {
    let base = root.join("js").join("base");
    let manifest: BaseManifest = match std::fs::read(base.join("manifest.json")) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("the base manifest is unreadable: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("PiDroid's source is not installed on this phone yet".into())
        }
        Err(e) => return Err(format!("the base manifest is unreadable: {e}")),
    };
    let mut files = BTreeMap::new();
    read_src(&base.join("src"), "src", &mut files).map_err(|e| format!("reading the source failed: {e}"))?;
    let base_tree = Tree { files };
    let overlay = GenerationStore::peek(root).and_then(|s| s.active()).map(|(_, o, _)| o).unwrap_or_default();
    let (tree, overlay) = match overlay.apply(&base_tree) {
        Ok(t) => (t, overlay),
        Err(e) => {
            log::warn!(target: "pidroid::jsbuild", "the active overlay does not apply to the base ({e}); using the base");
            (base_tree, Overlay::default())
        }
    };
    Ok(Effective { tree, manifest, overlay })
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
    let v: Value = serde_json::from_str(json).map_err(|e| format!("BadHandle: bad {name} arguments: {e}"))?;
    crate::host_args::parse(&v).map_err(|e| format!("BadHandle: bad {name} arguments: {e}"))
}

fn proposer_only(ext: &Option<String>, what: &str) -> Result<(), String> {
    if ext.as_deref() == Some(PROPOSER) {
        Ok(())
    } else {
        Err(format!("BadHandle: only {PROPOSER} {what}"))
    }
}

/// Host function `source_edit {ext, call, path, replace?}` -> `{draft, base_hash, from}`: copies
/// the current source's `path` (a tree path under `src/`) to `/workspace/src-drafts/<path>`.
/// `from` is `"overlay"` when the active generation changed the file, else `"base"`; a path the
/// source does not have gets an empty draft, `from: "new"`, `base_hash: "new"`. `base_hash` is the
/// base file's SHA-256, which the overlay's entry is tied to. A draft that exists is kept unless
/// `replace`. Only [`PROPOSER`] may call it. The write is authorized for tool call `call`.
pub(crate) fn edit_host_fn(vfs: Arc<Vfs>, root: PathBuf) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, root) = (vfs.clone(), root.clone());
        async move { blocking(move || edit(&vfs, &root, &json).map(|v| v.to_string())).await }
    })
}

fn edit(vfs: &Vfs, root: &Path, json: &str) -> Result<Value, String> {
    let args: EditArgs = parse(json, "source_edit")?;
    proposer_only(&args.ext, "edits source")?;
    let path = args.path.as_str();
    check_path(path).map_err(overlay_error)?;
    check_path_within(path, MAX_DEPTH).map_err(|m| format!("invalid: {m}"))?;
    if path.ends_with(DELETED_SUFFIX) {
        return Err(format!("invalid: {path}: a {DELETED_SUFFIX} file is a deletion marker, not a source file"));
    }
    let draft = format!("{DRAFTS}/{path}");
    let resolved = vfs.resolve(&draft, FsOp::Write, args.call.as_deref()).map_err(|e| e.message)?;
    let disk = resolved.disk().map_err(|e| e.message)?.to_path_buf();
    let eff = load_effective(root)?;
    let io = |e: std::io::Error| format!("{draft}: {e}");
    match std::fs::symlink_metadata(&disk) {
        Ok(_) if !args.replace => {
            return Err(format!("{draft} already exists; edit it, or pass replace: true to start over from the current source"))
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
    let base_hash = eff.manifest.files.get(path).cloned().unwrap_or_else(|| NEW_FILE.to_string());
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

/// Host function `source_propose {ext, call, description}` -> `{digest, files, bytes, changes}`:
/// snapshots the drafts against the current source ([`snapshot_drafts`]) and stages the
/// [`DraftSet`] in `proposals`. Refused with [`NO_CHANGE`] when nothing differs. Only [`PROPOSER`]
/// may call it. It stages and never installs.
pub(crate) fn propose_host_fn(vfs: Arc<Vfs>, root: PathBuf, proposals: Arc<SourceProposals>) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, root, proposals) = (vfs.clone(), root.clone(), proposals.clone());
        async move { blocking(move || propose(&vfs, &root, &proposals, &json).map(|v| v.to_string())).await }
    })
}

fn propose(vfs: &Vfs, root: &Path, proposals: &SourceProposals, json: &str) -> Result<Value, String> {
    let args: ProposeArgs = parse(json, "source_propose")?;
    proposer_only(&args.ext, "proposes source changes")?;
    let description = args.description.trim();
    if description.is_empty() {
        return Err("invalid: description: say what the change does and why".into());
    }
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(format!("invalid: description: at most {MAX_DESCRIPTION_CHARS} characters"));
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
    let out = json!({"digest": set.digest12(), "files": set.overlay.files.len(), "bytes": bytes, "changes": changes});
    proposals.stage(StagedSource { description: description.to_string(), drafts: Arc::new(set) });
    Ok(out)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("invalid: source host call panicked: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> Tree {
        Tree { files: files.iter().map(|(p, b)| (p.to_string(), b.as_bytes().to_vec())).collect() }
    }

    fn manifest(t: &Tree) -> BaseManifest {
        BaseManifest {
            files: t.files.iter().map(|(p, b)| (p.clone(), hex_sha256(b))).collect(),
            build_commit: "c".into(),
            interface_version: 1,
            rolldown: "r".into(),
            quickjs: "q".into(),
        }
    }

    fn base() -> Tree {
        tree(&[("src/a.ts", "a\n"), ("src/b.ts", "b\n"), ("build-config.json", "{}")])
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

    #[test]
    fn snapshot_ignores_unchanged_drafts() {
        let b = base();
        let d = drafts(&[("src/a.ts", "a\n"), ("src/b.ts", "B\n")]);
        let set = snapshot_dir(d.path(), &b, &manifest(&b)).unwrap();
        assert_eq!(set.overlay.files.keys().collect::<Vec<_>>(), vec!["src/b.ts"]);
        assert!(matches!(set.overlay.files["src/b.ts"], OverlayEntry::Edited { .. }));
        assert_eq!(set.digest, set.overlay.digest());
        // Nothing changed, or no drafts at all: nothing to propose.
        let same = drafts(&[("src/a.ts", "a\n")]);
        assert_eq!(snapshot_dir(same.path(), &b, &manifest(&b)).unwrap_err(), NO_CHANGE);
        assert_eq!(snapshot_dir(&same.path().join("none"), &b, &manifest(&b)).unwrap_err(), NO_CHANGE);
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
        let d = drafts(&[("src/b.ts.deleted", ""), ("src/c.ts.deleted", ""), ("src/d.ts", "d\n")]);
        let set = snapshot_dir(d.path(), &eff, &m).unwrap();
        let o = &set.overlay.files;
        assert!(matches!(o["src/a.ts"], OverlayEntry::Edited { .. }), "carried over");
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
        assert!(err(&[("src/nope.ts.deleted", "")]).contains("src/nope.ts: cannot be deleted, it is not a file of the current source"));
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
        let many: Vec<(String, String)> = (0..=MAX_FILES).map(|i| (format!("src/n{i}.ts"), "x".into())).collect();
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

    #[test]
    fn only_source_edit_may_call_the_host_fns() {
        let edit: EditArgs = parse(r#"{"ext":"source-edit","path":"src/a.ts"}"#, "source_edit").unwrap();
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
