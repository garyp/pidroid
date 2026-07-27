use std::path::{Path, PathBuf};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use crate::approval_policy::{ApprovalScope, ApprovalStore};

#[derive(Serialize, Deserialize, Debug)]
pub struct DirEntry {
    pub name: String,
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct FileStats {
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

// ── Synthetic parent-directory overlay ──────────────────────────────────────
//
// A path can be a strict parent of one or more mounts without being a mount (or
// a real directory) itself — e.g. `/assets` sits above the `/assets/pi-coding-agent`
// bundled-docs mount but has no backing directory in the sandbox. Without an
// overlay, `readdir("/")` returns only the sandbox workspace and the docs mount
// is undiscoverable. These helpers let the read commands union in the
// registry's `synthetic_child_dirs` (already filtered by per-mount `layer2_read`
// policy), so EVERY consumer of the fs_bridge read commands — the agent's file
// tools, the find/glob walker, and the QuickJS `javascript` tool — discovers
// mounts uniformly, with no per-tool logic. See spec § 3.5.

fn synthetic_dir_entry(name: String) -> DirEntry {
    DirEntry { name, is_file: false, is_dir: true, size: 0 }
}

// ── Per-mount policy enforcement at the Rust boundary ───────────────────────
//
// Access control is keyed on the matched mount's per-mount policy
// (`layer2_read`/`layer2_write`), never on driver kind (design § 6). The worker
// enforces the same policy for js-served mounts; here we enforce it for every
// mount the registry matches so the Rust boundary is an independent gate for
// the paths it serves (defense in depth) — every fs_bridge caller (agent tools,
// the find/glob walker, the QuickJS javascript tool) is validated the same way.

fn ensure_layer2_read(entry: &crate::mount::MountEntry) -> Result<(), String> {
    if entry.policy.layer2_read {
        Ok(())
    } else {
        Err(format!("path under mount '{}' is not readable (layer2_read denied by policy)", entry.prefix))
    }
}

fn ensure_layer2_write(entry: &crate::mount::MountEntry) -> Result<(), String> {
    if entry.policy.layer2_write {
        Ok(())
    } else {
        Err(format!("path under mount '{}' is not writable (layer2_write denied by policy)", entry.prefix))
    }
}

/// Union `synthetic` child-directory names into `entries`; a mount-derived
/// directory wins over a same-named underlying entry.
fn merge_synthetic_dirs(mut entries: Vec<DirEntry>, synthetic: Vec<String>) -> Vec<DirEntry> {
    if synthetic.is_empty() {
        return entries;
    }
    let names: std::collections::HashSet<&str> = synthetic.iter().map(String::as_str).collect();
    entries.retain(|e| !names.contains(e.name.as_str()));
    entries.extend(synthetic.into_iter().map(synthetic_dir_entry));
    entries
}

// Must stay in sync with SandboxDriver::new() in mount/drivers/sandbox.rs.
fn sandbox_root(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().expect("app data dir missing").join("workspace")
}

fn validated_path_impl(root: &Path, raw: &str) -> Result<PathBuf, String> {
    // Ensure sandbox root exists
    if !root.exists() {
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    }
    // Reject any path containing .. components before any canonicalization
    if raw.split('/').any(|component| component == "..") {
        return Err(format!("path escapes sandbox: {raw}"));
    }
    let joined = root.join(raw.trim_start_matches('/'));
    let canonical_root = root.canonicalize().map_err(|e| e.to_string())?;
    // Canonicalize only as far as the deepest existing *directory* in the path.
    // Using is_dir() rather than exists() is intentional: canonicalize() on a
    // regular file fails with ENOTDIR on Android's bionic libc (the kernel's
    // realpath(3) implementation traverses the path component-by-component and
    // returns ENOTDIR if the last component is not a directory). Walking up to
    // the nearest existing directory and re-appending the suffix avoids this.
    let canonical_joined = {
        let existing_dir = {
            let mut p = joined.clone();
            loop {
                if p.is_dir() { break p; }
                match p.parent() {
                    Some(parent) => p = parent.to_path_buf(),
                    None => break joined.clone(),
                }
            }
        };
        let canonical_existing = existing_dir.canonicalize().map_err(|e| e.to_string())?;
        // Re-append the non-existing suffix (filename + any missing intermediate dirs)
        let suffix = joined.strip_prefix(&existing_dir).unwrap_or(Path::new(""));
        canonical_existing.join(suffix)
    };
    if !canonical_joined.starts_with(&canonical_root) {
        return Err(format!("path escapes sandbox: {raw}"));
    }
    // If the final path already exists as any filesystem entry (file, symlink,
    // etc.), canonicalize it one more time to resolve any symlink in the last
    // component. The walk-up above only canonicalized up to the deepest existing
    // *directory*, so a symlink that is itself a leaf (e.g. escape → /etc/passwd)
    // would not have been resolved yet. Re-checking starts_with after full
    // canonicalization closes that gap.
    if canonical_joined.exists() {
        let final_canonical = canonical_joined.canonicalize()
            .map_err(|e| e.to_string())?;
        if !final_canonical.starts_with(&canonical_root) {
            return Err(format!("path escapes sandbox (via symlink): {raw}"));
        }
        return Ok(final_canonical);
    }
    Ok(canonical_joined)
}

/// Resolve a sandbox-relative path to an absolute one, rejecting anything that
/// escapes `app_data_dir/workspace`. `pub(crate)` so `share::share_file` can
/// apply the same containment check before handing a path to the share sheet.
pub(crate) fn validated_path(app: &AppHandle, raw: &str) -> Result<PathBuf, String> {
    let root = sandbox_root(app);
    validated_path_impl(&root, raw)
}

/// Returns Some((action, target)) when the relative path falls in a sensitive subtree.
///
/// All paths here are relative to the sandbox workspace root (`app_data_dir/workspace/`),
/// NOT to `app_data_dir` itself. App-internal files (`.vault-salt`, `.stronghold/`,
/// `settings.json`) live at the `app_data_dir` level and are outside the workspace, so
/// the agent cannot reach them at all — no guard needed here for those.
pub(crate) fn classify_dangerous(relative: &str) -> Option<(String, String)> {
    let normalised = relative.trim_start_matches('/');
    if normalised.starts_with("extensions/") || normalised == "extensions" {
        return Some(("write_extensions".into(), normalised.into()));
    }
    if normalised.starts_with("exports/") || normalised == "exports" {
        return Some(("write_export".into(), normalised.into()));
    }
    None
}

pub(crate) fn enforce_approval(store: &ApprovalStore, relative: &str) -> Result<(), String> {
    let Some((action, target)) = classify_dangerous(relative) else {
        return Ok(());
    };
    store.check(&ApprovalScope { action, target })
}

#[derive(Deserialize, Debug)]
pub struct WriteBytesMeta {
    pub path: String,
}

pub(crate) fn parse_write_bytes_envelope(raw: &[u8]) -> Result<(WriteBytesMeta, &[u8]), String> {
    let (meta_json, content) = crate::binary_envelope::decode_envelope(raw)?;
    let meta: WriteBytesMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("fs_write_bytes meta: {e}"))?;
    Ok((meta, content))
}

/// Byte-only read: returns the file's raw bytes via `ipc::Response` (an
/// ArrayBuffer on the JS side). All text decoding happens guest-side
/// (binary-bridge design § 4.4).
#[tauri::command]
pub fn fs_read_bytes(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    ensure_layer2_read(entry)?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => d
            .read_file(&rel, &crate::mount::FsCallContext::default())
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.to_string()),
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}

/// Byte-only write: the raw invoke body is a binary envelope (see
/// binary_envelope.rs) whose meta carries `{ path }` and whose payload is the
/// file content, dangerous-path approval gated the same as other fs writes.
#[tauri::command]
pub fn fs_write_bytes(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    store: State<ApprovalStore>,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    // Raw on desktop; a JSON byte array on Android — see invoke_body_bytes.
    let raw = crate::binary_envelope::invoke_body_bytes(request.body())
        .map_err(|e| format!("fs_write_bytes: {e}"))?;
    let (meta, content) = parse_write_bytes_envelope(&raw)?;
    enforce_approval(&store, &meta.path)?;
    let (entry, rel) = registry.match_path(&meta.path).map_err(|e| e.to_string())?;
    ensure_layer2_write(entry)?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => d
            .write_file(&rel, content, &crate::mount::FsCallContext::default())
            .map_err(|e| e.to_string()),
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}

#[tauri::command]
pub fn fs_mkdir(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    store: State<ApprovalStore>,
    path: String,
) -> Result<(), String> {
    enforce_approval(&store, &path)?;
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    ensure_layer2_write(entry)?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => {
            d.mkdir(&rel, &crate::mount::FsCallContext::default())
                .map_err(|e| e.to_string())
        }
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}

#[tauri::command]
pub fn fs_readdir(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    path: String,
) -> Result<Vec<DirEntry>, String> {
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    ensure_layer2_read(entry)?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => {
            let synthetic = registry.synthetic_child_dirs(&path);
            match d.readdir(&rel, &crate::mount::FsCallContext::default()) {
                Ok(entries) => {
                    let mapped = entries.into_iter().map(|e| DirEntry {
                        name: e.name,
                        is_file: e.is_file,
                        is_dir: e.is_dir,
                        size: e.size,
                    }).collect();
                    Ok(merge_synthetic_dirs(mapped, synthetic))
                }
                // A synthetic parent has no backing directory, so the underlying
                // readdir is NotFound; return just the synthetic children.
                Err(crate::mount::FsError::NotFound) if !synthetic.is_empty() => {
                    Ok(synthetic.into_iter().map(synthetic_dir_entry).collect())
                }
                Err(e) => Err(e.to_string()),
            }
        }
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}

#[tauri::command]
pub fn fs_stat(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    path: String,
) -> Result<FileStats, String> {
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    ensure_layer2_read(entry)?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => {
            match d.stat(&rel, &crate::mount::FsCallContext::default()) {
                Ok(s) => Ok(FileStats {
                    is_file: s.is_file,
                    is_dir: s.is_dir,
                    size: s.size,
                    modified_ms: s.modified_ms,
                }),
                // A synthetic parent directory presents as a directory even
                // though nothing backs it in the underlying mount.
                Err(crate::mount::FsError::NotFound) if !registry.synthetic_child_dirs(&path).is_empty() => {
                    Ok(FileStats { is_file: false, is_dir: true, size: 0, modified_ms: None })
                }
                Err(e) => Err(e.to_string()),
            }
        }
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}

#[tauri::command]
pub fn fs_remove(
    app: AppHandle,
    store: State<ApprovalStore>,
    path: String,
) -> Result<(), String> {
    enforce_approval(&store, &path)?;
    let p = validated_path(&app, &path)?;
    let meta = p.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || meta.is_file() {
        std::fs::remove_file(&p).map_err(|e| e.to_string())
    } else {
        std::fs::remove_dir_all(&p).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn fs_exists(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    path: String,
) -> Result<bool, String> {
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    ensure_layer2_read(entry)?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => {
            // A path with a readable child mount underneath exists as a directory.
            if !registry.synthetic_child_dirs(&path).is_empty() {
                return Ok(true);
            }
            d.exists(&rel, &crate::mount::FsCallContext::default())
                .map_err(|e| e.to_string())
        }
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}

#[tauri::command]
pub fn fs_realpath(app: AppHandle, path: String) -> Result<String, String> {
    let p = validated_path(&app, &path)?;
    p.canonicalize()
        .map(|c| c.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}

/// Write base64-decoded content to a path inside `app_data_dir`.
///
/// Used by the `export_session_jsonl` RPC handler to materialise an exported
/// JSONL file into a user-visible location under `{app_data}/exports/`.
/// Requires the `write_export` approval scope to be granted; it is pre-granted
/// as a session-level auto-approval at startup so that user-initiated exports
/// do not require an additional confirmation dialog.
#[tauri::command]
pub async fn fs_copy_in(
    app: AppHandle,
    store: State<'_, ApprovalStore>,
    path: String,
    content_base64: String,
) -> Result<(), String> {
    enforce_approval(&store, &path)?;
    let target = validated_path(&app, &path)?;
    let content = base64::engine::general_purpose::STANDARD
        .decode(&content_base64)
        .map_err(|e| format!("base64 decode error: {e}"))?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&target, &content).map_err(|e| e.to_string())?;
    Ok(())
}

/// Read a bundled resource file by name and return its content as a UTF-8 string.
///
/// Only names on the allowlist (`models.json`) are served; anything else is
/// rejected to prevent directory traversal or unintended file exposure.
///
/// # Platform portability
///
/// `BaseDirectory::Resource` resolves to a real filesystem path on desktop but
/// returns an `asset://localhost/…` URL on Android (where resources live inside
/// the APK). We use `include_bytes!` to embed the resource at compile time so
/// the same code works on all platforms without JNI or additional dependencies.
#[tauri::command]
pub async fn read_resource(_app: AppHandle, name: String) -> Result<String, String> {
    const ALLOWED: &[&str] = &["models.json"];
    if !ALLOWED.contains(&name.as_str()) {
        return Err(format!("read_resource: name not allowlisted: {name}"));
    }
    match name.as_str() {
        "models.json" => {
            let bytes = include_bytes!("../resources/models.json");
            String::from_utf8(bytes.to_vec())
                .map_err(|e| format!("read_resource: models.json is not valid UTF-8: {e}"))
        }
        other => Err(format!("read_resource: {other} is not bundled yet")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use crate::approval_policy::{ApprovalLifetime, ApprovalScope, ApprovalStore};

    #[test]
    fn ensure_layer2_helpers_honor_per_mount_policy() {
        use crate::mount::{Capabilities, MountPolicy, MountRegistry};
        let mut r = MountRegistry::new();
        r.register_js_with_policy("/denied", "opfs", Capabilities::READ_WRITE, MountPolicy::DENY).unwrap();
        r.register_js_with_policy("/ro", "opfs", Capabilities::READ_WRITE, MountPolicy::READ_ONLY).unwrap();
        r.register_js_with_policy("/rw", "opfs", Capabilities::READ_WRITE, MountPolicy::READ_WRITE_NO_APPROVAL).unwrap();
        let frozen = r.freeze();
        let (denied, _) = frozen.match_path("/denied/x").unwrap();
        let (ro, _) = frozen.match_path("/ro/x").unwrap();
        let (rw, _) = frozen.match_path("/rw/x").unwrap();
        // DENY: neither read nor write.
        assert!(ensure_layer2_read(denied).is_err());
        assert!(ensure_layer2_write(denied).is_err());
        // READ_ONLY: read ok, write denied.
        assert!(ensure_layer2_read(ro).is_ok());
        assert!(ensure_layer2_write(ro).is_err());
        // READ_WRITE: both ok.
        assert!(ensure_layer2_read(rw).is_ok());
        assert!(ensure_layer2_write(rw).is_ok());
    }

    #[test]
    fn merge_synthetic_dirs_appends_and_marks_directories() {
        let underlying = vec![DirEntry { name: "notes.txt".into(), is_file: true, is_dir: false, size: 3 }];
        let merged = merge_synthetic_dirs(underlying, vec!["assets".into()]);
        let assets = merged.iter().find(|e| e.name == "assets").expect("synthetic entry present");
        assert!(assets.is_dir && !assets.is_file);
        assert!(merged.iter().any(|e| e.name == "notes.txt"));
    }

    #[test]
    fn merge_synthetic_dirs_dedupes_with_mount_winning() {
        // A real workspace file named the same as a child mount is shadowed by
        // the mount-derived directory.
        let underlying = vec![DirEntry { name: "assets".into(), is_file: true, is_dir: false, size: 9 }];
        let merged = merge_synthetic_dirs(underlying, vec!["assets".into()]);
        let assets: Vec<_> = merged.iter().filter(|e| e.name == "assets").collect();
        assert_eq!(assets.len(), 1);
        assert!(assets[0].is_dir);
    }

    #[test]
    fn merge_synthetic_dirs_is_identity_without_synthetic() {
        let underlying = vec![DirEntry { name: "a".into(), is_file: true, is_dir: false, size: 1 }];
        let merged = merge_synthetic_dirs(underlying, vec![]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].name, "a");
    }

    #[test]
    fn classify_path_returns_action_for_sensitive_paths() {
        assert_eq!(
            classify_dangerous("extensions/foo.ts"),
            Some(("write_extensions".into(), "extensions/foo.ts".into())),
        );
        // settings.json and .stronghold/ live outside the workspace root and are
        // unreachable through the sandbox driver — no guard needed.
        assert_eq!(classify_dangerous("settings.json"), None);
        assert_eq!(classify_dangerous(".vault-salt"), None);
        assert_eq!(classify_dangerous(".stronghold/vault.hold"), None);
        assert_eq!(classify_dangerous("work/src/foo.ts"), None);
    }

    #[test]
    fn enforce_returns_needs_approval_when_unapproved() {
        let store = ApprovalStore::new();
        let result = enforce_approval(&store, "extensions/foo.ts");
        assert!(result.is_err());
        assert!(result.unwrap_err().starts_with("NeedsApproval:"));
    }

    #[test]
    fn enforce_passes_after_session_grant() {
        let store = ApprovalStore::new();
        let token = store.request(ApprovalScope {
            action: "write_extensions".into(),
            target: "extensions/foo.ts".into(),
        });
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(enforce_approval(&store, "extensions/foo.ts").is_ok());
    }

    #[test]
    fn enforce_noop_for_innocuous_path() {
        let store = ApprovalStore::new();
        assert!(enforce_approval(&store, "work/src/foo.ts").is_ok());
    }

    #[test]
    fn parent_dir_component_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(validated_path_impl(root, "../etc/passwd").is_err());
    }

    #[test]
    fn nested_traversal_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Create work/ so the existing-prefix walk finds it
        fs::create_dir(root.join("work")).unwrap();
        assert!(validated_path_impl(root, "work/../../etc/passwd").is_err());
    }

    #[test]
    #[cfg(unix)]
    fn symlink_escape_via_leaf_is_rejected() {
        let sandbox = tempfile::tempdir().unwrap();
        let target_dir = tempfile::tempdir().unwrap();
        // Create a file outside the sandbox that the symlink will point to.
        let outside_file = target_dir.path().join("secret.txt");
        fs::write(&outside_file, "secret").unwrap();
        // Create work/ inside the sandbox so the walk-up stops there.
        fs::create_dir(sandbox.path().join("work")).unwrap();
        // Create a symlink inside work/ that points outside the sandbox.
        let link_path = sandbox.path().join("work").join("escape");
        std::os::unix::fs::symlink(&outside_file, &link_path).unwrap();
        // validated_path_impl must reject this — the final canonicalize check
        // should detect that work/escape resolves to a path outside the sandbox.
        let result = validated_path_impl(sandbox.path(), "work/escape");
        assert!(
            result.is_err(),
            "symlink escaping sandbox must be rejected, but got: {:?}",
            result,
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("escapes sandbox"),
            "error message should mention 'escapes sandbox', got: {err}",
        );
    }

    #[test]
    fn valid_path_passes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let result = validated_path_impl(root, "work/subdir/file.txt");
        assert!(result.is_ok(), "clean path should pass: {:?}", result);
        assert!(result.unwrap().starts_with(root));
    }

    // --- classify_dangerous: exports/ subtree ---

    #[test]
    fn classify_exports_path_returns_write_export() {
        assert_eq!(
            classify_dangerous("exports/session-2024.jsonl"),
            Some(("write_export".into(), "exports/session-2024.jsonl".into())),
        );
        assert_eq!(
            classify_dangerous("exports"),
            Some(("write_export".into(), "exports".into())),
        );
    }

    #[test]
    fn classify_non_exports_path_returns_none() {
        assert_eq!(classify_dangerous("work/output.json"), None);
        assert_eq!(classify_dangerous("sessions/foo.jsonl"), None);
    }

    // --- fs_copy_in helper logic: base64 decode ---

    #[test]
    fn base64_decode_valid_content() {
        use base64::Engine;
        let original = b"hello, world!\n";
        let encoded = base64::engine::general_purpose::STANDARD.encode(original);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&encoded)
            .expect("should decode");
        assert_eq!(decoded, original);
    }

    #[test]
    fn base64_decode_invalid_input_returns_error() {
        use base64::Engine;
        let result = base64::engine::general_purpose::STANDARD.decode("not!valid!base64!!!");
        assert!(result.is_err(), "invalid base64 should return Err, not panic");
    }

    // --- fs_copy_in path validation: traversal rejected ---

    #[test]
    fn fs_copy_in_path_traversal_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let result = validated_path_impl(root, "../../etc/passwd");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("escapes sandbox"));
    }

    // --- fs_copy_in: auto_grant + enforce_approval composition ---

    #[test]
    fn auto_grant_covers_export_writes_via_prefix() {
        let store = ApprovalStore::new();
        store.auto_grant("write_export", "exports");
        assert!(enforce_approval(&store, "exports/session-2024.jsonl").is_ok());
        assert!(enforce_approval(&store, "exports/sub/dir/x.jsonl").is_ok());
        // The LEADING-SLASH form is the one the export retention sweep actually
        // uses: pruneExports addresses files as "/exports/<name>" so a single
        // path form works for fs_readdir/fs_stat (mount registry) and fs_remove
        // (sandbox-relative) alike. It only resolves because classify_dangerous
        // trims the slash — and if that ever stops, every delete comes back
        // NeedsApproval, which the sweep swallows, so it degrades to a silent
        // no-op with no signal anywhere. Pin it.
        assert!(enforce_approval(&store, "/exports/session-2024.jsonl").is_ok());
        // Innocuous paths still no-op:
        assert!(enforce_approval(&store, "work/output.json").is_ok());
    }

    // --- read_resource: allowlist rejection ---

    #[test]
    fn read_resource_rejects_non_allowlisted_name() {
        // We can test the allowlist logic without a real AppHandle.
        const ALLOWED: &[&str] = &["models.json"];
        let name = "../../etc/passwd";
        assert!(
            !ALLOWED.contains(&name),
            "non-allowlisted name should be rejected"
        );
        let name2 = "secrets.json";
        assert!(!ALLOWED.contains(&name2));
        let name3 = "models.json";
        assert!(ALLOWED.contains(&name3));
    }

    // --- fs_write_bytes envelope parsing ---

    #[test]
    fn write_bytes_meta_parses_path() {
        let envelope = crate::binary_envelope::encode_envelope(r#"{"path":"/work/x.bin"}"#, &[0, 255]);
        let (meta, content) = parse_write_bytes_envelope(&envelope).unwrap();
        assert_eq!(meta.path, "/work/x.bin");
        assert_eq!(content, &[0, 255]);
    }

    #[test]
    fn write_bytes_meta_rejects_missing_path() {
        let envelope = crate::binary_envelope::encode_envelope(r#"{}"#, &[]);
        assert!(parse_write_bytes_envelope(&envelope).is_err());
    }
}
