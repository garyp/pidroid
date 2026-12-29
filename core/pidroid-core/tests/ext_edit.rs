//! Plan 2d Task 7 (owner answer 13): `edit_extension` copies the active installed version of an
//! extension back into the agent's draft, byte for byte, so it can change it and propose it
//! again. Rust (`ext_edit`) refuses built-ins, unknown and turned-off extensions, files that no
//! longer match the pin, and a draft that already has files unless `replace` is set.

use crate::common;

use common::{install, test_config, tool_calls_sse, tool_results, within};

use std::path::{Path, PathBuf};

use pidroid_core::agent::Agent;
use pidroid_core::ext::snapshot::{read_with, EXTENSION_WALK_RULES};
use pidroid_core::ext::{ProposalCard, Snapshot};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0, 1];

/// The greeter fixture at 1.0.0, with a skill holding a PNG.
fn greeter() -> Snapshot {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter");
    let mut snap = Snapshot::default();
    for f in ["package.json", "index.ts", "test.ts"] {
        snap.files
            .insert(f.into(), std::fs::read(base.join(f)).unwrap());
    }
    snap.files.insert(
        "skills/pics/SKILL.md".into(),
        b"---\nname: pics\ndescription: Pictures.\n---\nShow them.\n".to_vec(),
    );
    snap.files
        .insert("skills/pics/assets/logo.png".into(), PNG.to_vec());
    snap
}

fn draft(dir: &Path) -> PathBuf {
    dir.join("vfs/workspace/ext-drafts/greeter")
}

async fn agent_on(dir: &Path, first: &[String]) -> (Agent, ScriptedServer) {
    let mut scripts: Vec<_> = first.iter().map(|f| common::script(f)).collect();
    scripts.extend((0..4).map(|_| common::script(HELLO)));
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let agent = within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap();
    (agent, server)
}

/// `ext_edit` as `edit_extension` calls it.
async fn edit(agent: &Agent, args: Value) -> Result<Value, String> {
    let mut args = args;
    args["ext"] = json!("extension-install");
    let out = agent
        .debug_host_call("ext_edit", Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

/// The names in `dir` (the drafts directory): no hidden temporary sibling is left.
fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn edit_copies_active_version_exactly() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter()]);
    let calls = tool_calls_sse(&[("edit_extension", json!({"name": "greeter"}))]);
    let (agent, _server) = agent_on(dir.path(), &[calls]).await;
    within("submit", agent.submit("edit greeter", "r1", None))
        .await
        .unwrap();
    assert_eq!(
        tool_results(&agent).await,
        vec![
            "Copied greeter 1.0.0 to /workspace/ext-drafts/greeter/. Edit it, raise version and call propose_extension."
                .to_string()
        ]
    );
    // `fs:/workspace:write` is a default allow: no card.
    assert!(agent.approvals().pending().unwrap().is_empty());
    let copied = read_with(&draft(dir.path()), &EXTENSION_WALK_RULES).unwrap();
    assert_eq!(copied, greeter());
    assert_eq!(
        names(&dir.path().join("vfs/workspace/ext-drafts")),
        vec!["greeter"]
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_refuses_existing_draft() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter()]);
    std::fs::create_dir_all(draft(dir.path())).unwrap();
    std::fs::write(draft(dir.path()).join("mine.txt"), "my work").unwrap();
    let (agent, _server) = agent_on(dir.path(), &[]).await;
    let err = edit(&agent, json!({"name": "greeter"})).await.unwrap_err();
    assert_eq!(
        err,
        "/workspace/ext-drafts/greeter already has files; pass replace: true to overwrite it, or edit that draft"
    );
    assert_eq!(names(&draft(dir.path())), vec!["mine.txt"]);
    assert_eq!(
        std::fs::read_to_string(draft(dir.path()).join("mine.txt")).unwrap(),
        "my work"
    );
    // An empty draft directory is no work to lose.
    std::fs::remove_file(draft(dir.path()).join("mine.txt")).unwrap();
    let v = edit(&agent, json!({"name": "greeter"})).await.unwrap();
    assert_eq!(
        v,
        json!({"draft": "/workspace/ext-drafts/greeter", "version": "1.0.0"})
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_replace_clears_first() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter()]);
    // A deep tree only in the old draft.
    let deep = draft(dir.path()).join("a/b/c/d/e/f/g");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("old.txt"), "old").unwrap();
    std::fs::write(draft(dir.path()).join("index.ts"), "// mine\n").unwrap();
    let (agent, _server) = agent_on(dir.path(), &[]).await;
    let v = edit(&agent, json!({"name": "greeter", "replace": true}))
        .await
        .unwrap();
    assert_eq!(v["version"], "1.0.0");
    assert!(!draft(dir.path()).join("a").exists());
    let copied = read_with(&draft(dir.path()), &EXTENSION_WALK_RULES).unwrap();
    assert_eq!(copied, greeter());
    assert_eq!(
        names(&dir.path().join("vfs/workspace/ext-drafts")),
        vec!["greeter"]
    );
    within("close", agent.close()).await.unwrap();
}

/// Review M1: two concurrent edits of one name, each over an existing draft, leave one
/// complete copy and no temporary sibling.
#[tokio::test]
async fn concurrent_edits_leave_one_complete_copy() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter()]);
    let (agent, _server) = agent_on(dir.path(), &[]).await;
    for round in 0..20 {
        let deep = draft(dir.path()).join("a/b/c");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("old.txt"), format!("old {round}")).unwrap();
        let (a, b) = tokio::join!(
            edit(&agent, json!({"name": "greeter", "replace": true})),
            edit(&agent, json!({"name": "greeter", "replace": true})),
        );
        assert!(a.is_ok() || b.is_ok(), "round {round}: {a:?} {b:?}");
        for r in [&a, &b] {
            if let Err(e) = r {
                assert!(e.contains("call edit_extension again"), "{e}");
            }
        }
        let copied = read_with(&draft(dir.path()), &EXTENSION_WALK_RULES).unwrap();
        assert_eq!(copied, greeter(), "round {round}");
        assert_eq!(
            names(&dir.path().join("vfs/workspace/ext-drafts")),
            vec!["greeter"],
            "round {round}"
        );
    }
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_unknown_and_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter()]);
    let (agent, _server) = agent_on(dir.path(), &[]).await;
    assert_eq!(
        edit(&agent, json!({"name": "nope"})).await.unwrap_err(),
        "no installed extension named nope"
    );
    within("off", agent.deactivate("greeter")).await.unwrap();
    assert_eq!(
        edit(&agent, json!({"name": "greeter"})).await.unwrap_err(),
        "greeter is turned off; the user can turn it on in Settings → Extensions, and its versions are readable under /extensions/greeter/"
    );
    assert!(!draft(dir.path()).exists());
    // Only the install flow's built-in calls it.
    let out = agent
        .debug_host_call(
            "ext_edit",
            Message::json(json!({"ext": "greeter", "name": "greeter"}).to_string()),
        )
        .await
        .unwrap_err();
    assert!(out.starts_with("BadHandle"), "{out}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_builtin_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _server) = agent_on(dir.path(), &[]).await;
    assert_eq!(
        edit(&agent, json!({"name": "docs"})).await.unwrap_err(),
        "docs is built into PiDroid and cannot be edited"
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_pin_mismatch_refused() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter()]);
    let (agent, _server) = agent_on(dir.path(), &[]).await;
    std::fs::write(
        dir.path()
            .join("vfs/extensions/greeter/1.0.0/skills/pics/SKILL.md"),
        "changed",
    )
    .unwrap();
    assert_eq!(
        edit(&agent, json!({"name": "greeter"})).await.unwrap_err(),
        "greeter 1.0.0: its files no longer match what the user installed"
    );
    assert!(!draft(dir.path()).exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn edit_then_propose_shows_version_diff() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter()]);
    let (agent, _server) = agent_on(dir.path(), &[]).await;
    edit(&agent, json!({"name": "greeter"})).await.unwrap();
    let pkg = draft(dir.path()).join("package.json");
    let text = std::fs::read_to_string(&pkg).unwrap();
    std::fs::write(&pkg, text.replace("\"1.0.0\"", "\"1.0.1\"")).unwrap();
    let out = agent
        .debug_host_call(
            "ext_propose",
            Message::json(json!({"ext": "extension-install", "name": "greeter"}).to_string()),
        )
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["version"], "1.0.1", "{v}");
    let proposals = agent.extensions().proposals().unwrap();
    let card: ProposalCard = serde_json::from_str(&proposals[0].1).unwrap();
    let diff = agent.extensions().debug_card_diff(&card.diff_digest);
    assert_eq!(card.previous.as_deref(), Some("1.0.0"));
    // Against the installed version: only the version line changed, the PNG not at all.
    assert_eq!(
        diff.lines()
            .filter(|l| (l.starts_with('+') || l.starts_with('-'))
                && !l.starts_with("+++")
                && !l.starts_with("---"))
            .collect::<Vec<_>>(),
        vec!["-  \"version\": \"1.0.0\",", "+  \"version\": \"1.0.1\","],
        "{}",
        diff
    );
    assert!(!diff.contains("Binary file"), "{}", diff);
    assert_eq!(card.skills.len(), 1);
    assert!(card.skills[0].shown_in_full && !card.skills[0].new);
    within("close", agent.close()).await.unwrap();
}
