//! The read-only `/resources` mount (plan 1d Task 4): unpacked from the embedded archive at
//! start when its digest changed, readable by default, never writable, never exported, and
//! announced to the model by the `docs` section.

use crate::common;

use common::{script, tool_results, within};

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentError, SubmitOutcome};
use pidroid_core::export;
use pidroid_core::resources::{install_resources, RESOURCES_SHA256};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_READ: &str = include_str!("fixtures/anthropic_tool_read_resources.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write_resources.sse");
/// Test passphrase only.
const PASS: &str = "test-passphrase";

/// The `docs` section, verbatim (plan 1d Task 4).
const DOCS_SECTION: &str = "PiDroid documentation (read only when the user asks about the harness itself, its extensions, skills, codemode or how PiDroid works):
- Main documentation: /resources/README.md
- Additional docs: /resources/docs
- Examples: /resources/examples (extensions)
- Package sources: /resources/src (Pi Durable, pi-ai, pi-schema, chord, pi-codemode: README, .d.ts types and compiled .js)
- When reading PiDroid docs or examples, resolve docs/... under Additional docs and examples/... under Examples, not the current working directory
- When asked about: how PiDroid works (docs/how-pi-works.md), extensions (docs/extensions.md, docs/extension-ui.md for commands and UI slots, examples/durable/, examples/extensions/), skills (docs/skills.md), codemode scripts (docs/codemode.md)
- Before implementing harness changes, read the relevant docs and examples in full, following related cross-references.";

/// Request 0 gets `first` (if any), every later request the hello fixture.
async fn server(first: Option<&str>) -> ScriptedServer {
    let mut scripts: Vec<Vec<Step>> = first.into_iter().map(script).collect();
    scripts.extend((0..4).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// Starts an agent on `dir`, waiting for an earlier one's lock to go.
async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    within("start", async {
        loop {
            match Agent::start(test_config(dir, &server.origin())).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

/// A JSON-only host call: `Ok(value)` or `Err((code, message))`.
async fn host(agent: &Agent, name: &str, args: Value) -> Result<Value, (String, String)> {
    host_bufs(agent, name, args, vec![]).await
}

async fn host_bufs(
    agent: &Agent,
    name: &str,
    args: Value,
    bufs: Vec<Vec<u8>>,
) -> Result<Value, (String, String)> {
    let out = agent
        .debug_host_call(
            name,
            Message {
                json: args.to_string(),
                bufs,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{name} rejected: {e}"));
    let v: Value = serde_json::from_str(&out.json).unwrap();
    if v["ok"] == json!(true) {
        Ok(v["value"].clone())
    } else {
        Err((
            v["error"]["code"].as_str().unwrap().to_string(),
            v["error"]["message"].as_str().unwrap().to_string(),
        ))
    }
}

#[tokio::test]
async fn resources_installed_and_readable() {
    let server = server(Some(TOOL_READ)).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    for path in [
        "/resources/docs/extensions.md",
        "/resources/docs/extension-ui.md",
        "/resources/src/@earendil-works/pi-durable/package.json",
    ] {
        let info = host(&agent, "vfs_info", json!({ "path": path }))
            .await
            .unwrap_or_else(|e| panic!("{path}: {e:?}"));
        assert_eq!(info["kind"], "file", "{path}");
    }
    let outcome = within("submit", agent.submit("read the docs", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert!(agent.approvals().pending().unwrap().is_empty());
    let results = tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(results[0].contains("# PiDroid"), "{}", results[0]);
    within("close", agent.close()).await.unwrap();
}

/// Plan 2a Task 10: the example extension ships as an installable draft: its `package.json` is a valid manifest.
#[tokio::test]
async fn example_draft_shipped() {
    let server = server(None).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let base = "/resources/examples/extensions/ask-before-sharing";
    for f in ["package.json", "index.ts", "test.ts"] {
        let info = host(&agent, "vfs_info", json!({ "path": format!("{base}/{f}") }))
            .await
            .unwrap_or_else(|e| panic!("{f}: {e:?}"));
        assert_eq!(info["kind"], "file", "{f}");
    }
    let json = std::fs::read(
        dir.path()
            .join("vfs/resources/examples/extensions/ask-before-sharing/package.json"),
    )
    .unwrap();
    let m = pidroid_core::ext::parse_manifest(&json).unwrap();
    assert_eq!(m.name, "ask-before-sharing");
    within("close", agent.close()).await.unwrap();
}

/// The `plan-notes` example ships as an installable draft: its `package.json` is a valid manifest, and it is the
/// worked example `docs/extension-ui.md` points to.
#[tokio::test]
async fn plan_notes_example_shipped() {
    let server = server(None).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let base = "/resources/examples/extensions/plan-notes";
    for f in ["package.json", "index.ts", "test.ts"] {
        let info = host(&agent, "vfs_info", json!({ "path": format!("{base}/{f}") }))
            .await
            .unwrap_or_else(|e| panic!("{f}: {e:?}"));
        assert_eq!(info["kind"], "file", "{f}");
    }
    let json = std::fs::read(
        dir.path()
            .join("vfs/resources/examples/extensions/plan-notes/package.json"),
    )
    .unwrap();
    let m = pidroid_core::ext::parse_manifest(&json).unwrap();
    assert_eq!(m.name, "plan-notes");
    let doc =
        std::fs::read_to_string(dir.path().join("vfs/resources/docs/extension-ui.md")).unwrap();
    assert!(doc.contains("examples/extensions/plan-notes/"));
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn resources_are_read_only() {
    let server = server(Some(TOOL_WRITE)).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let err = host_bufs(
        &agent,
        "vfs_write",
        json!({"path": "/resources/x.md", "data": {"$buf": 0}, "append": false}),
        vec![b"x".to_vec()],
    )
    .await
    .unwrap_err();
    assert_eq!(err.0, "permission_denied");
    assert!(
        err.1
            .starts_with("CapabilityDenied: Not allowed: write /fs/resources/x.md"),
        "{err:?}"
    );
    assert!(!dir.path().join("vfs/resources/x.md").exists());

    let outcome = within("submit", agent.submit("write the readme", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert!(agent.approvals().pending().unwrap().is_empty());
    let results = tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    // Blocked by the gate, with no card: the default is a final deny.
    assert!(
        results[0].contains("CapabilityDenied: Not allowed: write /fs/resources/"),
        "{}",
        results[0]
    );
    let readme = std::fs::read_to_string(dir.path().join("vfs/resources/README.md")).unwrap();
    assert!(readme.contains("# PiDroid"));
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn unpacked_only_when_changed() {
    let server = server(None).await;
    let dir = tempfile::tempdir().unwrap();
    let vfs = dir.path().join("vfs");
    let readme = vfs.join("resources/README.md");
    let stamp = vfs.join("resources/.sha256");

    let agent = start(dir.path(), &server).await;
    assert_eq!(std::fs::read_to_string(&stamp).unwrap(), RESOURCES_SHA256);
    let ino = std::fs::metadata(&readme).unwrap().ino();
    within("close", agent.close()).await.unwrap();

    let agent = start(dir.path(), &server).await;
    assert!(!install_resources(&vfs).unwrap());
    assert_eq!(std::fs::metadata(&readme).unwrap().ino(), ino);
    within("close", agent.close()).await.unwrap();

    std::fs::write(&stamp, "0000").unwrap();
    std::fs::write(vfs.join("resources/stray.md"), "stray").unwrap();
    let agent = start(dir.path(), &server).await;
    assert_ne!(std::fs::metadata(&readme).unwrap().ino(), ino);
    assert!(!vfs.join("resources/stray.md").exists());
    assert_eq!(std::fs::read_to_string(&stamp).unwrap(), RESOURCES_SHA256);
    assert!(!vfs.join("resources.tmp").exists() && !vfs.join("resources.old").exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn resources_not_exported() {
    export::debug_set_work_factor(Some(10));
    let server = server(None).await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data");
    let agent = start(&root, &server).await;
    assert!(root.join("vfs/resources/README.md").is_file());
    let out = dir.path().join("out.age");
    let summary = within("export", agent.export(&out, PASS)).await.unwrap();
    assert_eq!(summary.files, 0, "{summary:?}");
    within("close", agent.close()).await.unwrap();

    let bytes = std::fs::read(&out).unwrap();
    let d = age::Decryptor::new(&bytes[..]).unwrap();
    let id = age::scrypt::Identity::new(PASS.to_string().into());
    let r = d
        .decrypt(std::iter::once(&id as &dyn age::Identity))
        .unwrap();
    let mut tar = tar::Archive::new(r);
    let paths: Vec<String> = tar
        .entries()
        .unwrap()
        .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
        .collect();
    assert!(!paths.is_empty());
    assert!(!paths.iter().any(|p| p.contains("resources")), "{paths:?}");
}

/// Every string anywhere in `v`.
fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

#[tokio::test]
async fn section_text() {
    let server = server(None).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let requests = server.requests();
    let first: Value = serde_json::from_slice(&requests[0].body).unwrap();
    let mut texts = vec![];
    strings(&first["system"], &mut texts);
    let tagged = format!("<docs>\n{DOCS_SECTION}\n</docs>");
    assert!(
        texts.iter().any(|t| t.contains(&tagged)),
        "no docs section in {texts:?}"
    );
    within("close", agent.close()).await.unwrap();
}
