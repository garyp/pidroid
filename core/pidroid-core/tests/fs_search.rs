//! The fs-search built-in (plan 1d Task 7): `grep`, `find` and `ls` over the VFS, with
//! pi-coding-agent 1.6.1's parameters and output format, gitignore applied, `/shared` asking
//! like any other fs read, and every line cut before an agent-chosen regex runs on it (F15).

mod common;

use std::path::Path;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentError, SubmitOutcome};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// `grep {pattern: "needle", path: "/files"}`.
const TOOL_GREP: &str = include_str!("fixtures/anthropic_tool_grep.sse");

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// One Anthropic SSE answer that calls `tool` with `input`.
fn tool_call_sse(tool: &str, input: &Value) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":tool,"input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ),
        ev(
            "content_block_stop",
            json!({"type":"content_block_stop","index":0}),
        ),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    let mut scripts = vec![script(first)];
    scripts.extend((0..3).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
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

async fn tool_results(agent: &Agent) -> Vec<String> {
    let out = agent
        .debug_call("agent", "debugToolResults", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

async fn tool_details(agent: &Agent) -> Vec<Value> {
    let out = agent
        .debug_call("agent", "debugToolDetails", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

/// Writes `text` at VFS path `vfs` (e.g. `/files/a.md`) under data dir `dir`.
fn put(dir: &Path, vfs: &str, text: &[u8]) {
    let host = dir.join("vfs").join(vfs.trim_start_matches('/'));
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    std::fs::write(host, text).unwrap();
}

/// Runs one turn whose model makes the tool call in `first`, answered without parking; returns
/// that call's result text and details (the conversation's latest).
async fn one_call(dir: &Path, first: &str) -> (String, Value) {
    let server = server(first).await;
    let agent = start(dir, &server).await;
    let id = format!("r{}", tool_results(&agent).await.len());
    let outcome = within("submit", agent.submit("search", &id)).await.unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert!(agent.approvals().pending().unwrap().is_empty());
    let results = tool_results(&agent).await;
    let details = tool_details(&agent).await;
    assert!(!results.is_empty() && results.len() == details.len());
    within("close", agent.close()).await.unwrap();
    (
        results.last().unwrap().clone(),
        details.last().unwrap().clone(),
    )
}

#[tokio::test]
async fn grep_finds_in_files() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "/files/notes/a.md", b"needle\n");
    put(dir.path(), "/files/notes/b.md", b"hay\n");
    let (text, details) = one_call(dir.path(), TOOL_GREP).await;
    assert_eq!(text, "/files/notes/a.md:1: needle");
    assert_eq!(details["matches"], 1);
    assert_eq!(details["files"], 1);
    assert_eq!(details["truncated"], false);
    assert_eq!(
        details["_pidroid"],
        json!({"ext": "fs-search", "ver": "1.0.0"})
    );
}

#[tokio::test]
async fn gitignore_respected() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("vfs/workspace/proj/.git")).unwrap();
    put(dir.path(), "/workspace/proj/.gitignore", b"secret.txt\n");
    put(dir.path(), "/workspace/proj/secret.txt", b"needle\n");
    put(dir.path(), "/workspace/proj/open.txt", b"needle\n");
    let call = tool_call_sse(
        "grep",
        &json!({"pattern": "needle", "path": "/workspace/proj"}),
    );
    let (text, _) = one_call(dir.path(), &call).await;
    assert_eq!(text, "/workspace/proj/open.txt:1: needle");

    // `find` and `ls` with no path search the cwd (/workspace); find applies gitignore too.
    let call = tool_call_sse("find", &json!({"pattern": "*.txt"}));
    let (text, _) = one_call(dir.path(), &call).await;
    assert_eq!(text, "proj/open.txt");
    let call = tool_call_sse("ls", &json!({"path": "/workspace/proj"}));
    let (text, _) = one_call(dir.path(), &call).await;
    assert_eq!(text, ".git/\n.gitignore\nopen.txt\nsecret.txt");
}

#[tokio::test]
async fn limit_note() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "/files/many.txt",
        "needle\n".repeat(150).as_bytes(),
    );
    let (text, details) = one_call(dir.path(), TOOL_GREP).await;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 101, "{text}");
    assert_eq!(lines[0], "/files/many.txt:1: needle");
    assert_eq!(lines[100], "[limit of 100 reached; narrow the search]");
    assert_eq!(details["matches"], 100);
    assert_eq!(details["truncated"], true);
}

#[tokio::test]
async fn shared_listing_asks() {
    let dir = tempfile::tempdir().unwrap();
    let call = tool_call_sse("grep", &json!({"pattern": "x", "path": "/shared"}));
    let server = server(&call).await;
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("search shared", "r1"))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "grep");
    assert_eq!(
        pending[0].request.capability().to_string(),
        "fs:/shared:read"
    );
    assert!(
        pending[0].description.contains("/shared"),
        "{:?}",
        pending[0]
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn backtracking_pattern_bounded() {
    let dir = tempfile::tempdir().unwrap();
    // 1 MiB: a million `a`s and a `b` on one line, the classic catastrophic case for `(a+)+$`.
    let mut big = vec![b'a'; 1024 * 1024 - 1];
    big.push(b'b');
    put(dir.path(), "/files/big.txt", &big);
    let call = tool_call_sse("grep", &json!({"pattern": "(a+)+$", "path": "/files"}));
    // `one_call` fails if the runtime trips its CPU budget (the turn would not answer).
    let (text, _) = one_call(dir.path(), &call).await;
    // The line was cut to 500 characters before matching: the `b` is gone, so it matches.
    assert_eq!(
        text,
        format!("/files/big.txt:1: {}... [truncated]", "a".repeat(500))
    );
}
