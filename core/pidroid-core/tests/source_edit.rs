//! The `source-edit` built-in's host functions (Phase 7 Task 11): `source_edit` copies a file of the effective source
//! (the base with the active generation's overlay applied) into `/workspace/src-drafts`, and `source_propose`
//! snapshots the drafts. Only `source-edit` may call them. The snapshot's own rules are unit-tested in
//! `jsbuild/proposal.rs`; this goes through the booted agent's host table.

mod common;

use common::{script, test_config, tool_calls_sse, tool_results, within};

use std::path::{Path, PathBuf};

use pidroid_core::agent::Agent;
use pidroid_core::jsbuild::{
    BaseManifest, GenMeta, GenerationStore, Overlay, OverlayEntry, SmokeResults,
};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

/// A file of the base's `src/` that exists in every build.
const FILE: &str = "src/host.ts";

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

/// An agent whose model makes one tool call per step, in order; [`step`] runs the next.
async fn start(dir: &Path, calls: Vec<(&'static str, Value)>) -> (Agent, ScriptedServer) {
    let scripts = calls
        .iter()
        .flat_map(|c| {
            vec![
                script(&tool_calls_sse(std::slice::from_ref(c))),
                script(HELLO),
            ]
        })
        .collect();
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let agent = within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap();
    (agent, server)
}

/// Runs the model's next call and returns the tool's result text. The host functions answer only a
/// running `edit_source` / `propose_source_change` call (the gate's lease token names it), so the tests
/// go through the tools.
async fn step(agent: &Agent, n: usize) -> String {
    within("submit", agent.submit("go", &format!("r{n}"), None))
        .await
        .unwrap();
    tool_results(agent).await.pop().expect("a tool result")
}

/// A host call as a caller of its own claims it, without a tool call behind it.
async fn claim(agent: &Agent, name: &str, args: Value) -> Result<Value, String> {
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
        description: "d".into(),
    };
    GenerationStore::open(dir)
        .unwrap()
        .install(&o, meta)
        .unwrap();
}

#[tokio::test]
async fn edit_source_copies_the_effective_file() {
    let dir = tempfile::tempdir().unwrap();
    let calls = vec![
        ("edit_source", json!({"path": FILE})),
        ("edit_source", json!({"path": FILE})),
        ("edit_source", json!({"path": FILE, "replace": true})),
        ("edit_source", json!({"path": "src/overlay-new.ts"})),
    ];
    let (agent, _s) = start(dir.path(), calls).await;
    let t = step(&agent, 0).await;
    assert!(
        t.starts_with(&format!(
            "Created /workspace/src-drafts/{FILE}: a copy of the file."
        )),
        "{t}"
    );
    assert_eq!(
        std::fs::read(draft(dir.path(), FILE)).unwrap(),
        base_file(dir.path(), FILE)
    );
    // An existing draft is not overwritten without `replace`.
    std::fs::write(draft(dir.path(), FILE), "mine").unwrap();
    let t = step(&agent, 1).await;
    assert!(t.contains("already exists"), "{t}");
    assert_eq!(
        std::fs::read_to_string(draft(dir.path(), FILE)).unwrap(),
        "mine"
    );
    // With an active overlay, the overlay's file is the one copied.
    install_overlay(dir.path());
    let t = step(&agent, 2).await;
    assert!(t.contains("approved changes"), "{t}");
    assert_eq!(
        std::fs::read(draft(dir.path(), FILE)).unwrap(),
        b"// from the overlay\n"
    );
    step(&agent, 3).await;
    assert_eq!(
        std::fs::read(draft(dir.path(), "src/overlay-new.ts")).unwrap(),
        b"export const n = 1;\n"
    );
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
    let bad = [
        "node_modules/x/index.js",
        "build-config.json",
        "src/../build-config.json",
        "../src/a.ts",
        "/src/a.ts",
        "src//a.ts",
        "src\\a.ts",
        "src/a.css",
        "",
    ];
    let (agent, _s) = start(
        dir.path(),
        bad.iter()
            .map(|p| ("edit_source", json!({"path": p})))
            .collect(),
    )
    .await;
    for (i, p) in bad.iter().enumerate() {
        let t = step(&agent, i).await;
        assert!(t.contains("unsafe or unsupported path"), "{p:?}: {t}");
    }
    assert!(!dir.path().join("vfs/workspace/src-drafts").exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_source_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(
        dir.path(),
        vec![("edit_source", json!({"path": "src/brand-new/thing.ts"}))],
    )
    .await;
    let t = step(&agent, 0).await;
    assert!(t.contains("an empty draft for a new file"), "{t}");
    assert_eq!(
        std::fs::read(draft(dir.path(), "src/brand-new/thing.ts")).unwrap(),
        b""
    );
    within("close", agent.close()).await.unwrap();
}

/// The `ext` argument is a claim any caller can make: the core attributes the call by the gate's record of the
/// tool call behind it, so a claim without a running `edit_source` / `propose_source_change` call is refused.
#[tokio::test]
async fn only_source_edit_may_call_the_host_fns() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![]).await;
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
            let e = claim(&agent, name, a).await.unwrap_err();
            assert!(
                e.starts_with("BadHandle: only source-edit"),
                "{name} {ext}: {e}"
            );
        }
        // The right claim, with no tool call, or a made-up lease token.
        for call in [None, Some("0123456789abcdef0123456789abcdef")] {
            let mut a = args.clone();
            a["ext"] = json!("source-edit");
            if let Some(c) = call {
                a["call"] = json!(c);
            }
            let e = claim(&agent, name, a).await.unwrap_err();
            assert!(
                e.starts_with("BadHandle: only a running"),
                "{name} {call:?}: {e}"
            );
        }
    }
    assert!(!dir.path().join("vfs/workspace/src-drafts").exists());
    within("close", agent.close()).await.unwrap();
}

/// `js_overlay_export` answers only a running `open_pull_request` call of `github` (Phase 7 Task 17): the `ext` argument
/// is a claim, and a call without a lease of that tool (none, a made-up token, or another tool's) is refused, whatever
/// overlay is installed.
#[tokio::test]
async fn only_github_may_export_the_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![]).await;
    install_overlay(dir.path());
    for ext in [
        json!("source-edit"),
        json!("extension-install"),
        json!(7),
        Value::Null,
    ] {
        let e = claim(&agent, "js_overlay_export", json!({ "ext": ext }))
            .await
            .unwrap_err();
        assert!(
            e.starts_with("BadHandle: only a running open_pull_request tool call of github"),
            "{ext}: {e}"
        );
    }
    for call in [None, Some("0123456789abcdef0123456789abcdef")] {
        let mut a = json!({ "ext": "github" });
        if let Some(c) = call {
            a["call"] = json!(c);
        }
        let e = claim(&agent, "js_overlay_export", a).await.unwrap_err();
        assert!(
            e.starts_with("BadHandle: only a running open_pull_request"),
            "{call:?}: {e}"
        );
        assert!(!e.contains("overlay-new"), "no source in a refusal: {e}");
    }
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn propose_without_changes_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let calls = vec![
        ("propose_source_change", json!({"description": "nothing"})),
        ("edit_source", json!({"path": FILE})),
        ("propose_source_change", json!({"description": "nothing"})),
        ("propose_source_change", json!({"description": "  "})),
    ];
    let (agent, _s) = start(dir.path(), calls).await;
    assert_eq!(
        step(&agent, 0).await,
        "no draft differs from the current source"
    );
    step(&agent, 1).await;
    assert_eq!(
        step(&agent, 2).await,
        "no draft differs from the current source"
    );
    assert!(step(&agent, 3).await.contains("description"));
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn propose_snapshots_edits_deletions_and_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let calls = vec![
        ("edit_source", json!({"path": FILE})),
        ("edit_source", json!({"path": "src/added.ts"})),
        ("propose_source_change", json!({"description": "a change"})),
        ("propose_source_change", json!({"description": "a change"})),
    ];
    let (agent, _s) = start(dir.path(), calls).await;
    step(&agent, 0).await;
    let mut text = base_file(dir.path(), FILE);
    text.extend_from_slice(b"\n// edited by the agent\n");
    std::fs::write(draft(dir.path(), FILE), &text).unwrap();
    step(&agent, 1).await;
    std::fs::write(
        draft(dir.path(), "src/added.ts"),
        "export const added = 1;\n",
    )
    .unwrap();
    let victim = manifest(dir.path())
        .files
        .keys()
        .find(|p| p.starts_with("src/") && p.ends_with(".ts") && *p != FILE)
        .cloned()
        .unwrap();
    std::fs::write(draft(dir.path(), &format!("{victim}.deleted")), "").unwrap();
    let t = step(&agent, 2).await;
    assert!(t.starts_with("Snapshotted 3 changed files ("), "{t}");
    for want in [
        format!("edited {FILE}"),
        "new src/added.ts".to_string(),
        format!("deleted {victim}"),
    ] {
        assert!(t.contains(&want), "{want}: {t}");
    }
    std::fs::write(draft(dir.path(), "src/ghost.ts.deleted"), "").unwrap();
    let t = step(&agent, 3).await;
    assert!(
        t.contains("src/ghost.ts: cannot be deleted, it is not a file of the current source"),
        "{t}"
    );
    within("close", agent.close()).await.unwrap();
}
