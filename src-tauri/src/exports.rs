//! Session exports: written to the app cache dir, shared from there, pruned there.
//!
//! ## Why the cache dir and not the fs-bridge sandbox
//!
//! Exports used to land in `app_data_dir/workspace/exports`, and the Android
//! share sheet handed them out from there. That forced a `<root-path>` in
//! `file_paths.xml`: `FileProvider` has no path type that maps to the data dir
//! (`files-path` is `<dataDir>/files`, a *sibling* of `workspace/`), so the only
//! tag that could address the file was the one rooted at `/`. A provider
//! authorised over the whole app data dir is a provider authorised over
//! `.stronghold/`, `.vault-salt` and `settings.json`, which live at that level
//! precisely so the agent cannot reach them — leaving a hand-written containment
//! check as the only thing keeping them out of a `content://` URI.
//!
//! Putting the file where `FileProvider` natively addresses it — the cache dir,
//! via `<cache-path>` — makes that structural instead: no configured root
//! resolves into the app data dir any more, so the credential vault cannot be
//! named by the provider at all. Not because a check rejects it, but because
//! there is no root it falls under.
//!
//! It also gets retention half-right for free: Android reclaims cache under
//! storage pressure, and "Clear cache" works. Only half, because eviction is not
//! prompt, so [`prune`] still caps what accumulates.
//!
//! ## Why retention lives in Rust now
//!
//! The previous sweep ran in TypeScript over the fs-bridge mounts. The cache dir
//! is deliberately outside those mounts (that is the point), so the sweep moved
//! here, next to the write that creates the files.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use tauri::{AppHandle, Manager};

/// Subdirectory of the app cache dir that holds exports.
///
/// Must match the `<cache-path>` entry in
/// `src-tauri/android/app/src/main/res/xml/file_paths.xml`.
pub(crate) const EXPORTS_SUBDIR: &str = "exports";

/// How many of the most recent exports to keep.
const KEEP_NEWEST: usize = 5;

/// Age past which an export is dropped even if it is within the keep count.
const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

pub(crate) fn exports_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_cache_dir()
        .map_err(|e| format!("export: no app cache dir: {e}"))?
        .join(EXPORTS_SUBDIR))
}

/// Reject anything that is not a plain filename.
///
/// The exports dir is addressed by name only — there are no subdirectories, and
/// a caller-supplied name must not be able to walk out of it. This is the Rust
/// half of the containment; `MainActivity.shareFile` re-checks independently.
fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("export: empty filename".to_string());
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(format!("export: filename must not contain a path separator: {name}"));
    }
    if name == "." || name == ".." {
        return Err(format!("export: invalid filename: {name}"));
    }
    Ok(())
}

/// Write an exported session to the cache exports dir and return its absolute path.
///
/// Prunes older exports afterwards, sparing the file just written. Pruning is
/// best-effort: losing a retention pass is a storage nuisance, failing an export
/// is a user-visible bug.
#[tauri::command]
pub async fn export_write(
    app: AppHandle,
    name: String,
    content_base64: String,
) -> Result<String, String> {
    validate_name(&name)?;
    let dir = exports_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("export: create {dir:?}: {e}"))?;

    let content = base64::engine::general_purpose::STANDARD
        .decode(&content_base64)
        .map_err(|e| format!("export: base64 decode error: {e}"))?;

    let target = dir.join(&name);
    std::fs::write(&target, &content).map_err(|e| format!("export: write {target:?}: {e}"))?;

    if let Err(e) = prune(&dir, KEEP_NEWEST, MAX_AGE, Some(&name)) {
        eprintln!("export: retention sweep failed (ignored): {e}");
    }

    Ok(target.to_string_lossy().into_owned())
}

/// Resolve an absolute path and confirm it is inside the exports dir.
///
/// Used by `share_file` before handing anything to the share sheet.
pub(crate) fn resolve_in_exports(app: &AppHandle, path: &str) -> Result<PathBuf, String> {
    let dir = exports_dir(app)?;
    let canonical_dir = dir
        .canonicalize()
        .map_err(|e| format!("export: exports dir not available: {e}"))?;
    let candidate = Path::new(path)
        .canonicalize()
        .map_err(|e| format!("export: no such export {path}: {e}"))?;
    if !candidate.starts_with(&canonical_dir) {
        return Err(format!("export: path is outside the exports dir: {path}"));
    }
    if !candidate.is_file() {
        return Err(format!("export: not a file: {path}"));
    }
    Ok(candidate)
}

/// Delete exports beyond the newest `keep`, plus anything older than `max_age`.
///
/// `spare` is never deleted regardless of either rule — it is the file the caller
/// just wrote and may be handing to a share sheet right now. The recipient reads
/// the `content://` URI asynchronously, sometimes long after the chooser closes,
/// so there is no safe moment to delete it; capping what accumulates is the
/// answer instead of trying to time a delete.
///
/// Sorted by mtime rather than by any convention in the filename. Entries whose
/// metadata cannot be read sort oldest, so they are pruned by count but never by
/// age — an unreadable stat cannot cause a surprise deletion of something recent.
fn prune(
    dir: &Path,
    keep: usize,
    max_age: std::time::Duration,
    spare: Option<&str>,
) -> Result<Vec<String>, String> {
    let now = std::time::SystemTime::now();
    let mut entries: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();

    for entry in std::fs::read_dir(dir).map_err(|e| format!("read_dir {dir:?}: {e}"))? {
        let entry = entry.map_err(|e| format!("read_dir entry: {e}"))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        entries.push((path, modified));
    }

    entries.sort_by(|a, b| b.1.cmp(&a.1)); // newest first

    let mut removed = Vec::new();
    for (index, (path, modified)) in entries.iter().enumerate() {
        if let (Some(spare), Some(name)) = (spare, path.file_name().and_then(|n| n.to_str())) {
            if name == spare {
                continue;
            }
        }
        let over_count = index >= keep;
        let too_old = now
            .duration_since(*modified)
            .map(|age| age > max_age)
            .unwrap_or(false);
        if !over_count && !too_old {
            continue;
        }
        match std::fs::remove_file(path) {
            Ok(()) => removed.push(path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
            // A file we cannot delete is not worth failing an export over.
            Err(e) => eprintln!("export: could not remove {path:?}: {e}"),
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    /// Create `name` with an mtime `age` in the past.
    ///
    /// Uses `File::set_modified` (stable since 1.75) rather than pulling in a
    /// crate, and back-dates explicitly rather than relying on creation order —
    /// the sort is by mtime, so the test should control mtime directly.
    fn seed(dir: &Path, name: &str, age: Duration) -> PathBuf {
        let path = dir.join(name);
        let file = std::fs::File::create(&path).unwrap();
        use std::io::Write as _;
        (&file).write_all(b"{}\n").unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
        path
    }

    #[test]
    fn validate_name_rejects_traversal_and_separators() {
        assert!(validate_name("session-1.jsonl").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name("../../etc/passwd").is_err());
        assert!(validate_name("sub/dir.jsonl").is_err());
        assert!(validate_name("back\\slash.jsonl").is_err());
    }

    #[test]
    fn prune_keeps_the_newest_and_drops_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..8u64 {
            seed(dir.path(), &format!("s-{i}.jsonl"), Duration::from_secs(i * 60));
        }
        let removed = prune(dir.path(), 5, MAX_AGE, None).unwrap();
        assert_eq!(removed.len(), 3, "removed: {removed:?}");
        // s-0..s-4 are the newest five and must survive.
        for i in 0..5u64 {
            assert!(dir.path().join(format!("s-{i}.jsonl")).exists(), "s-{i} should survive");
        }
    }

    #[test]
    fn prune_never_removes_the_spared_file() {
        let dir = tempfile::tempdir().unwrap();
        // Make the spared file look OLDEST, so only the explicit guard saves it.
        seed(dir.path(), "being-shared.jsonl", Duration::from_secs(9999));
        for i in 0..7u64 {
            seed(dir.path(), &format!("s-{i}.jsonl"), Duration::from_secs(i));
        }
        let removed = prune(dir.path(), 5, MAX_AGE, Some("being-shared.jsonl")).unwrap();
        assert!(!removed.iter().any(|n| n == "being-shared.jsonl"), "removed: {removed:?}");
        assert!(dir.path().join("being-shared.jsonl").exists());
        assert!(!removed.is_empty(), "something over the cap should still go");
    }

    #[test]
    fn prune_drops_files_past_the_age_limit_within_the_keep_count() {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path(), "fresh.jsonl", Duration::from_secs(60));
        seed(dir.path(), "ancient.jsonl", MAX_AGE + Duration::from_secs(60));
        let removed = prune(dir.path(), 5, MAX_AGE, None).unwrap();
        assert_eq!(removed, vec!["ancient.jsonl".to_string()]);
        assert!(dir.path().join("fresh.jsonl").exists());
    }

    #[test]
    fn prune_ignores_non_jsonl_files_and_directories() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"x").unwrap();
        std::fs::create_dir(dir.path().join("subdir")).unwrap();
        for i in 0..8u64 {
            seed(dir.path(), &format!("s-{i}.jsonl"), Duration::from_secs(i * 60));
        }
        prune(dir.path(), 5, MAX_AGE, None).unwrap();
        assert!(dir.path().join("notes.txt").exists());
        assert!(dir.path().join("subdir").exists());
    }
}
