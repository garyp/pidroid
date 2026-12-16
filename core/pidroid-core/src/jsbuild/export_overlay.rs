//! The active overlay generation, as the `github` built-in's `open_pull_request` sends it (spec D):
//! [`export_overlay`] reads it and [`host_fn`] answers the host function `js_overlay_export` with it.
//!
//! The answer is `{generation, baseCommit, buildCommit, files: [{path, content}], smoke: [{name, passed, detail?}]}`:
//! - `generation`: the active generation's id (parked generations are never active, so never exported);
//! - `baseCommit`: the commit the generation was made against (`GenMeta::base_commit`, re-stamped when an APK update
//!   kept its files, [`super::reconcile`]): the pull request's parent. `buildCommit` is the installed APK's commit;
//! - `files`: each changed path in the tree's own form (`src/...`, sorted), its bytes in base64, or `content: null` for a
//!   file the overlay deletes (the `<path>.deleted` marker of a draft; the pull request deletes it);
//! - `smoke`: what the smoke suite found when the generation was approved.
//!
//! Only a running `open_pull_request` tool call of the `github` built-in may call it, as only `source-edit` calls the
//! source host functions: the `ext` argument is a claim, and the lease token `call` names a call the approval gate
//! recorded, with its tool name. The answer holds source files, never a secret: the GitHub token is sealed in egress and
//! reaches no host function.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::generations::{GenerationStore, SmokeResult};
use super::overlay::OverlayEntry;
use super::source::BaseManifest;
use crate::broker::Broker;
use crate::runtime::{json_host_fn, HostFn};

/// The built-in allowed to call `js_overlay_export`.
pub const EXPORTER: &str = "github";
/// The tool whose running call may.
pub const EXPORT_TOOL: &str = "open_pull_request";

/// What `js_overlay_export` has nothing to answer with.
pub const NO_OVERLAY: &str =
    "There are no edits to send: no change to PiDroid's own source is installed.";

/// One changed path of the export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExportFile {
    /// The path in the source tree (`src/agent.ts`).
    pub path: String,
    /// The file's bytes, base64 (standard alphabet); `None` for a deletion (a tombstone).
    pub content: Option<String>,
}

/// The active generation, ready for a pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayExport {
    pub generation: u64,
    /// The commit the generation was made against.
    pub base_commit: String,
    /// The commit the installed APK was built from.
    pub build_commit: String,
    pub files: Vec<ExportFile>,
    pub smoke: Vec<SmokeResult>,
}

/// Why there is nothing to export.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("{}", NO_OVERLAY)]
    NoOverlay,
    #[error(
        "PiDroid cannot read the source changes installed on this phone ({0}), so it cannot send them. Nothing was sent."
    )]
    Unreadable(String),
}

/// The active generation of `store`, as the pull request needs it. `base` is the installed APK's manifest. No active
/// generation (the base alone, or only parked ones) is [`ExportError::NoOverlay`]; one that cannot be read is
/// [`ExportError::Unreadable`], never "no overlay".
pub fn export_overlay(
    store: &GenerationStore,
    base: &BaseManifest,
) -> Result<OverlayExport, ExportError> {
    let (generation, overlay, meta) = store
        .read_active()
        .map_err(|e| ExportError::Unreadable(e.to_string()))?
        .ok_or(ExportError::NoOverlay)?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let files = overlay
        .files
        .iter()
        .map(|(path, entry)| ExportFile {
            path: path.clone(),
            content: match entry {
                OverlayEntry::Edited { bytes, .. } | OverlayEntry::New { bytes } => {
                    Some(b64.encode(bytes))
                }
                OverlayEntry::Deleted { .. } => None,
            },
        })
        .collect();
    Ok(OverlayExport {
        generation,
        base_commit: meta.base_commit,
        build_commit: base.build_commit.clone(),
        files,
        smoke: meta.smoke.results,
    })
}

/// Arguments of `js_overlay_export`.
#[derive(Deserialize)]
struct Args {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
}

/// Whether the caller is a running `open_pull_request` call of [`EXPORTER`], by the gate's own record.
fn check_caller(broker: &Broker, args: &Args) -> Result<(), String> {
    let leased = args.call.as_deref().and_then(|t| broker.lease_tool(t));
    if args.ext.as_deref() == Some(EXPORTER) && leased.as_deref() == Some(EXPORT_TOOL) {
        Ok(())
    } else {
        Err(format!(
            "BadHandle: only a running {EXPORT_TOOL} tool call of {EXPORTER} exports the source changes"
        ))
    }
}

fn read_manifest(root: &Path) -> Result<BaseManifest, ExportError> {
    let path = root.join("js").join("base").join("manifest.json");
    let bytes = std::fs::read(&path)
        .map_err(|e| ExportError::Unreadable(format!("the base manifest: {e}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| ExportError::Unreadable(format!("the base manifest: {e}")))
}

/// [`export_overlay`] over the data directory `root`, read-only ([`GenerationStore::peek`]: nothing is created or swept).
fn export_from(root: &Path) -> Result<OverlayExport, ExportError> {
    let store = GenerationStore::peek(root).ok_or(ExportError::NoOverlay)?;
    export_overlay(&store, &read_manifest(root)?)
}

/// Host function `js_overlay_export {ext, call}` -> [`OverlayExport`]. Only a running `open_pull_request` call of the
/// `github` built-in may call it; the error text is the agent's.
pub(crate) fn host_fn(root: PathBuf, broker: Arc<Broker>) -> HostFn {
    json_host_fn(move |json: String| {
        let (root, broker) = (root.clone(), broker.clone());
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad js_overlay_export arguments: {e}"))?;
            let args: Args = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad js_overlay_export arguments: {e}"))?;
            check_caller(&broker, &args)?;
            tokio::task::spawn_blocking(move || {
                let out = export_from(&root).map_err(|e| e.to_string())?;
                serde_json::to_string(&out).map_err(|e| format!("encoding the export: {e}"))
            })
            .await
            .map_err(|e| format!("invalid: js_overlay_export panicked: {e}"))?
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::generations::{GenMeta, SmokeResults};
    use super::super::overlay::{hex_sha256, Overlay};
    use super::*;

    fn manifest(commit: &str) -> BaseManifest {
        BaseManifest {
            files: BTreeMap::new(),
            build_commit: commit.into(),
            repo_commit: String::new(),
            interface_version: 3,
            rolldown: "r".into(),
            quickjs: "q".into(),
        }
    }

    fn meta(base_commit: &str) -> GenMeta {
        GenMeta {
            base_commit: base_commit.into(),
            commit: base_commit.into(),
            interface: 3,
            created_ms: 1,
            smoke: SmokeResults {
                results: vec![
                    SmokeResult {
                        name: "boot".into(),
                        passed: true,
                        detail: None,
                    },
                    SmokeResult {
                        name: "turn".into(),
                        passed: false,
                        detail: Some("slow".into()),
                    },
                ],
            },
            snapshot_digest: "d".into(),
            description: "d".into(),
        }
    }

    fn overlay() -> Overlay {
        let mut o = Overlay::default();
        o.files.insert(
            "src/agent.ts".into(),
            OverlayEntry::Edited {
                bytes: b"export const a = 1;\n".to_vec(),
                base_hash: hex_sha256(b"old"),
            },
        );
        o.files.insert(
            "src/new.ts".into(),
            OverlayEntry::New {
                bytes: vec![0, 255, 7],
            },
        );
        o.files.insert(
            "src/old.ts".into(),
            OverlayEntry::Deleted {
                base_hash: hex_sha256(b"gone"),
            },
        );
        o
    }

    #[test]
    fn overlay_export_includes_tombstones() {
        let dir = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(dir.path()).unwrap();
        assert_eq!(
            export_overlay(&store, &manifest("b")),
            Err(ExportError::NoOverlay)
        );
        let id = store.install(&overlay(), meta("basecommit")).unwrap();
        let out = export_overlay(&store, &manifest("buildcommit")).unwrap();
        assert_eq!(out.generation, id);
        assert_eq!(out.base_commit, "basecommit");
        assert_eq!(out.build_commit, "buildcommit");
        assert_eq!(
            out.files,
            vec![
                ExportFile {
                    path: "src/agent.ts".into(),
                    content: Some("ZXhwb3J0IGNvbnN0IGEgPSAxOwo=".into()),
                },
                ExportFile {
                    path: "src/new.ts".into(),
                    content: Some("AP8H".into()),
                },
                // The deletion is a tombstone: no content, and it is still listed.
                ExportFile {
                    path: "src/old.ts".into(),
                    content: None,
                },
            ]
        );
        assert_eq!(out.smoke.len(), 2);
        // The wire shape the `github` built-in reads.
        let wire = serde_json::to_value(&out).unwrap();
        assert_eq!(wire["baseCommit"], "basecommit");
        assert_eq!(wire["files"][2]["content"], Value::Null);
        assert_eq!(
            wire["smoke"][0],
            serde_json::json!({"name": "boot", "passed": true})
        );
        assert_eq!(
            wire["smoke"][1],
            serde_json::json!({"name": "turn", "passed": false, "detail": "slow"})
        );
    }

    #[test]
    fn a_parked_or_base_only_state_exports_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(dir.path()).unwrap();
        let id = store.install(&overlay(), meta("c")).unwrap();
        store.park(id, "boot failed twice").unwrap();
        assert_eq!(
            export_overlay(&store, &manifest("b")),
            Err(ExportError::NoOverlay)
        );
        store.activate(None).unwrap();
        assert_eq!(
            export_overlay(&store, &manifest("b")),
            Err(ExportError::NoOverlay)
        );
    }

    #[test]
    fn the_export_follows_the_active_generation() {
        let dir = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(dir.path()).unwrap();
        let first = store.install(&overlay(), meta("one")).unwrap();
        let mut small = Overlay::default();
        small.files.insert(
            "src/x.ts".into(),
            OverlayEntry::New {
                bytes: b"x".to_vec(),
            },
        );
        let second = store.install(&small, meta("two")).unwrap();
        assert_eq!(
            export_overlay(&store, &manifest("b")).unwrap().generation,
            second
        );
        store.activate(Some(first)).unwrap();
        let out = export_overlay(&store, &manifest("b")).unwrap();
        assert_eq!((out.generation, out.base_commit.as_str()), (first, "one"));
    }

    #[test]
    fn export_from_reads_the_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        // No overlay directory at all.
        assert_eq!(export_from(dir.path()), Err(ExportError::NoOverlay));
        let store = GenerationStore::open(dir.path()).unwrap();
        store.install(&overlay(), meta("c")).unwrap();
        // An overlay but no base manifest: unreadable, not "no overlay".
        assert!(matches!(
            export_from(dir.path()),
            Err(ExportError::Unreadable(_))
        ));
        let base = dir.path().join("js").join("base");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(
            base.join("manifest.json"),
            serde_json::to_vec(&manifest("built")).unwrap(),
        )
        .unwrap();
        assert_eq!(export_from(dir.path()).unwrap().build_commit, "built");
    }
}
