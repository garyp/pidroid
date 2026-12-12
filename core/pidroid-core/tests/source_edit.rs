//! The `source-edit` built-in's host functions (Phase 7 Task 11): `source_edit` copies a file of the effective source
//! (the base with the active generation's overlay applied) into `/workspace/src-drafts`, and `source_propose`
//! snapshots the drafts. Only `source-edit` may call them. The snapshot's own rules are unit-tested in
//! `jsbuild/proposal.rs`; this goes through the booted agent's host table.

mod common;

use common::{test_config, within};

use std::path::{Path, PathBuf};

use pidroid_core::agent::Agent;
use pidroid_core::jsbuild::overlay::hex_sha256;
use pidroid_core::jsbuild::{
    BaseManifest, GenMeta, GenerationStore, Overlay, OverlayEntry, SmokeResults,
};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

/// A file of the base's `src/` that exists in every build.
const FILE: &str = "src/host.ts";

async fn start(dir: &Path) -> (Agent, ScriptedServer) {
    let server = ScriptedServer::start(vec![]).await;
    let agent = within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap();
    (agent, server)
}

async fn call(agent: &Agent, name: &str, mut args: Value) -> Result<Value, String> {
    if args.get("ext").is_none() {
        args["ext"] = json!("source-edit");
    }
    let out = agent
        .debug_host_call(name, Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

fn draft(dir: &Path, rel: &str) -> PathBuf {
    dir.join("vfs/workspace/src-drafts").join(rel)
}

fn base_file(dir: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(dir.join("js/base").join(rel)).unwrap()
}

fn manifest(dir: &Path) -> BaseManifest {
    serde_json::from_slice(&std::fs::read(dir.join("js/base/manifest.json")).unwrap()).unwrap()
}

/// Installs and activates a generation that edits `FILE` and adds `src/overlay-new.ts`.
fn install_overlay(dir: &Path) {
    let m = manifest(dir);
    let mut o = Overlay::default();
    o.files.insert(
        FILE.into(),
        OverlayEntry::Edited {
            bytes: b"// from the overlay\n".to_vec(),
            base_hash: m.files[FILE].clone(),
        },
    );
    o.files.insert(
        "src/overlay-new.ts".into(),
        OverlayEntry::New {
            bytes: b"export const n = 1;\n".to_vec(),
        },
    );
    let meta = GenMeta {
        base_commit: m.build_commit.clone(),
        interface: m.interface_version,
        created_ms: 1,
        smoke: SmokeResults { results: vec![] },
        snapshot_digest: "d".into(),
    };
    GenerationStore::open(dir)
        .unwrap()
        .install(&o, meta)
        .unwrap();
}

#[tokio::test]
async fn edit_source_copies_the_effective_file() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path()).await;
    // From the base.
    let v = call(&agent, "source_edit", json!({"path": FILE}))
        .await
        .unwrap();
    assert_eq!(v["draft"], format!("/workspace/src-drafts/{FILE}"));
    assert_eq!(v["from"], "base");
    assert_eq!(v["base_hash"], hex_sha256(&base_file(dir.path(), FILE)));
    assert_eq!(
        std::fs::read(draft(dir.path(), FILE)).unwrap(),
        base_file(dir.path(), FILE)
    );
    // An existing draft is not overwritten without `replace`.
    std::fs::write(draft(dir.path(), FILE), "mine").unwrap();
    let e = call(&agent, "source_edit", json!({"path": FILE}))
        .await
        .unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(
        std::fs::read_to_string(draft(dir.path(), FILE)).unwrap(),
        "mine"
    );
    // With an active overlay, the overlay's file is the one copied.
    install_overlay(dir.path());
    let v = call(
        &agent,
        "source_edit",
        json!({"path": FILE, "replace": true}),
    )
    .await
    .unwrap();
    assert_eq!(v["from"], "overlay");
    assert_eq!(
        v["base_hash"],
        hex_sha256(&base_file(dir.path(), FILE)),
        "the hash of the base file the overlay is tied to"
    );
    assert_eq!(
        std::fs::read(draft(dir.path(), FILE)).unwrap(),
        b"// from the overlay\n"
    );
    let v = call(&agent, "source_edit", json!({"path": "src/overlay-new.ts"}))
        .await
        .unwrap();
    assert_eq!(v["from"], "overlay");
    assert_eq!(v["base_hash"], "new");
    // No temporary file is left beside the drafts.
    let names: Vec<_> = std::fs::read_dir(draft(dir.path(), "src"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(names.iter().all(|n| !n.starts_with(".edit-")), "{names:?}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_source_refuses_node_modules_and_traversal() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path()).await;
    for bad in [
        "node_modules/x/index.js",
        "build-config.json",
        "src/../build-config.json",
        "../src/a.ts",
        "/src/a.ts",
        "src//a.ts",
        "src\\a.ts",
        "src/a\0.ts",
        "src/a.css",
        "src/",
        "",
    ] {
        let e = call(&agent, "source_edit", json!({"path": bad}))
            .await
            .unwrap_err();
        assert!(e.contains("unsafe or unsupported path"), "{bad:?}: {e}");
    }
    assert!(!dir.path().join("vfs/workspace/src-drafts").exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_source_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path()).await;
    let v = call(
        &agent,
        "source_edit",
        json!({"path": "src/brand-new/thing.ts"}),
    )
    .await
    .unwrap();
    assert_eq!(
        v,
        json!({"draft": "/workspace/src-drafts/src/brand-new/thing.ts", "base_hash": "new", "from": "new"})
    );
    assert_eq!(
        std::fs::read(draft(dir.path(), "src/brand-new/thing.ts")).unwrap(),
        b""
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn only_source_edit_may_call_the_host_fns() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path()).await;
    for (name, args) in [
        ("source_edit", json!({"path": FILE})),
        ("source_propose", json!({"description": "d"})),
    ] {
        for ext in [
            json!("extension-install"),
            json!("fs-tools"),
            json!(7),
            Value::Null,
        ] {
            let mut a = args.clone();
            a["ext"] = ext.clone();
            let e = call(&agent, name, a).await.unwrap_err();
            assert!(
                e.starts_with("BadHandle: only source-edit"),
                "{name} {ext}: {e}"
            );
        }
        let mut a = args.clone();
        a.as_object_mut().unwrap().remove("ext");
        a["ext"] = json!("extension-install");
        assert!(call(&agent, name, a)
            .await
            .unwrap_err()
            .starts_with("BadHandle"));
    }
    assert!(!dir.path().join("vfs/workspace/src-drafts").exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn propose_without_changes_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path()).await;
    // No drafts at all.
    let e = call(&agent, "source_propose", json!({"description": "nothing"}))
        .await
        .unwrap_err();
    assert_eq!(e, "no draft differs from the current source");
    // A draft that equals the source.
    call(&agent, "source_edit", json!({"path": FILE}))
        .await
        .unwrap();
    let e = call(&agent, "source_propose", json!({"description": "nothing"}))
        .await
        .unwrap_err();
    assert_eq!(e, "no draft differs from the current source");
    // An empty description is refused before anything is read.
    let e = call(&agent, "source_propose", json!({"description": "  "}))
        .await
        .unwrap_err();
    assert!(e.contains("description"), "{e}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn propose_snapshots_edits_deletions_and_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path()).await;
    call(&agent, "source_edit", json!({"path": FILE}))
        .await
        .unwrap();
    let mut text = base_file(dir.path(), FILE);
    text.extend_from_slice(b"\n// edited by the agent\n");
    std::fs::write(draft(dir.path(), FILE), &text).unwrap();
    call(&agent, "source_edit", json!({"path": "src/added.ts"}))
        .await
        .unwrap();
    std::fs::write(
        draft(dir.path(), "src/added.ts"),
        "export const added = 1;\n",
    )
    .unwrap();
    // Delete a base file by its marker; deleting a file the source lacks is refused.
    let victim = manifest(dir.path())
        .files
        .keys()
        .find(|p| p.starts_with("src/") && p.ends_with(".ts") && *p != FILE)
        .cloned()
        .unwrap();
    std::fs::write(draft(dir.path(), &format!("{victim}.deleted")), "").unwrap();
    let v = call(&agent, "source_propose", json!({"description": "a change"}))
        .await
        .unwrap();
    assert_eq!(v["files"], 3);
    let changes: Vec<(String, String)> = v["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["path"].as_str().unwrap().into(),
                c["change"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert!(
        changes.contains(&(FILE.into(), "edited".into())),
        "{changes:?}"
    );
    assert!(
        changes.contains(&("src/added.ts".into(), "new".into())),
        "{changes:?}"
    );
    assert!(
        changes.contains(&(victim.clone(), "deleted".into())),
        "{changes:?}"
    );
    assert_eq!(v["digest"].as_str().unwrap().len(), 12);
    std::fs::write(draft(dir.path(), "src/ghost.ts.deleted"), "").unwrap();
    let e = call(&agent, "source_propose", json!({"description": "a change"}))
        .await
        .unwrap_err();
    assert!(
        e.contains("src/ghost.ts: cannot be deleted, it is not a file of the current source"),
        "{e}"
    );
    within("close", agent.close()).await.unwrap();
}
