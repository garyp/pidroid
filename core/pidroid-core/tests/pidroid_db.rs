//! `pidroid:db`: namespaced SQL for built-in extensions, checked against `db:<namespace>` at
//! `sql_open` (plan 1d Task 1), and the built-in version stamp on tool results.

mod common;

use std::path::Path;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, SubmitOutcome};
use pidroid_core::broker::capability::{Capability, FsOp, Mode, Mount};
use pidroid_core::broker::{GrantScope, GrantSpec, Target};
use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![script(first), script(HELLO)])]).await
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap()
}

/// One raw host call, as JS would make it; `Err` is the message JS would see.
async fn call(agent: &Agent, name: &str, args: Value) -> Result<Value, String> {
    let out = agent
        .debug_host_call(name, Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

fn assert_code(res: Result<Value, String>, code: &str) {
    match res {
        Err(msg) => assert!(
            msg.starts_with(&format!("{code}:")),
            "expected {code}, got {msg}"
        ),
        Ok(v) => panic!("expected {code}, got Ok({v})"),
    }
}

#[tokio::test]
async fn namespace_opens_ext_file() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let open = call(
        &agent,
        "sql_open",
        json!({"namespace": "notes", "ext": "t"}),
    )
    .await
    .unwrap();
    let handle = open["handle"].clone();
    call(
        &agent,
        "sql_exec",
        json!({"handle": handle, "sql": "CREATE TABLE n(x)"}),
    )
    .await
    .unwrap();
    call(&agent, "sql_close", json!({ "handle": handle }))
        .await
        .unwrap();
    assert!(dir.path().join("db/ext/notes.db").exists());
    assert!(!dir.path().join("db/notes.db").exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn namespace_denied_by_grant() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    agent
        .grants()
        .set(GrantSpec {
            capability: Capability::Db {
                namespace: "notes".into(),
            },
            target: Target::Any,
            mode: Mode::Deny,
            scope: GrantScope::Always,
        })
        .unwrap();
    let res = call(
        &agent,
        "sql_open",
        json!({"namespace": "notes", "ext": "t"}),
    )
    .await;
    assert_code(res, "CapabilityDenied");
    assert!(!dir.path().join("db/ext/notes.db").exists());
    // Another namespace is unaffected.
    call(
        &agent,
        "sql_open",
        json!({"namespace": "other", "ext": "t"}),
    )
    .await
    .unwrap();
    within("close", agent.close()).await.unwrap();

    let policy = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let rows = policy.audit_tail(100).unwrap();
    assert!(
        rows.iter().any(|r| r.kind == "CapabilityDenied"
            && r.ext.as_deref() == Some("t")
            && r.detail["capability"] == "db:notes"),
        "{rows:?}"
    );
}

#[tokio::test]
async fn bad_namespace_refused() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let long = "a".repeat(65);
    for args in [
        json!({"namespace": "../x", "ext": "t"}),
        json!({"namespace": "A", "ext": "t"}),
        json!({"namespace": long, "ext": "t"}),
        json!({"namespace": "", "ext": "t"}),
        json!({"namespace": 7, "ext": "t"}),
        json!({"name": "notes.db", "namespace": "notes", "ext": "t"}),
    ] {
        assert_code(call(&agent, "sql_open", args.clone()).await, "BadHandle");
    }
    // 64 characters is the longest namespace.
    call(
        &agent,
        "sql_open",
        json!({"namespace": "a".repeat(64), "ext": "t"}),
    )
    .await
    .unwrap();
    assert!(!dir.path().join("x.db").exists());
    assert!(!dir.path().join("db/x.db").exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn builtin_tools_are_stamped() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    agent
        .grants()
        .set(GrantSpec {
            capability: Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Write,
            },
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    let outcome = within("submit", agent.submit("write it", "r1"))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert!(dir.path().join("vfs/files/notes.md").exists());
    let out = agent
        .debug_call("agent", "debugToolDetails", "[]")
        .await
        .unwrap();
    let details: Vec<Value> = serde_json::from_str(&out).unwrap();
    assert_eq!(details.len(), 1, "{details:?}");
    assert_eq!(
        details[0]["_pidroid"],
        json!({"ext": "fs-tools", "ver": "1.0.0"}),
        "{details:?}"
    );
    within("close", agent.close()).await.unwrap();
}

/// Every `pidroid:db` database gets the 256 MiB quota, `harness` included (the plain
/// `harness.db` gets 2 GiB).
#[tokio::test]
async fn ext_quota_is_256_mib() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let sqlite = agent.debug_sqlite().await.unwrap();
    for ns in ["notes", "harness"] {
        let open = call(&agent, "sql_open", json!({"namespace": ns, "ext": "t"}))
            .await
            .unwrap();
        let handle = open["handle"].as_u64().unwrap();
        let bytes = sqlite
            .debug_raw(handle, |c| {
                let pages: i64 = c
                    .query_row("PRAGMA max_page_count", [], |r| r.get(0))
                    .unwrap();
                let size: i64 = c.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap();
                pages * size
            })
            .unwrap();
        assert_eq!(bytes, 256 << 20, "{ns}");
    }
    drop(sqlite);
    within("close", agent.close()).await.unwrap();
}
