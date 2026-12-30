//! The fs-search built-in (plan 1d Task 7): `grep`, `find` and `ls` over the VFS, with
//! pi-coding-agent 1.6.1's parameters and output format, gitignore applied, `/shared` asking
//! like any other fs read, and every line cut before an agent-chosen regex runs on it (F15).

use crate::common;

use common::{script, tool_call_sse, tool_results, within};

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{test_config, tool_details};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec};
use pidroid_core::vfs::DirSharedFs;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// `grep {pattern: "needle", path: "/files"}`.
const TOOL_GREP: &str = include_str!("fixtures/anthropic_tool_grep.sse");

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    let mut scripts = vec![script(first)];
    scripts.extend((0..3).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// Starts an agent on `dir`, waiting for an earlier one's lock to go.
async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    start_with(test_config(dir, &server.origin())).await
}

async fn start_with(cfg: AgentConfig) -> Agent {
    within("start", async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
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
    let outcome = within("submit", agent.submit("search", &id, None))
        .await
        .unwrap();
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

/// What the listing leaves out is said: here a name that is not UTF-8.
#[tokio::test]
async fn a_name_that_is_not_utf8_is_reported() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "/files/a.md", b"needle\n");
    let bad = std::ffi::OsStr::from_bytes(b"bad\xff.md");
    std::fs::write(dir.path().join("vfs/files").join(bad), "needle\n").unwrap();
    let (text, details) = one_call(dir.path(), TOOL_GREP).await;
    assert_eq!(
        text,
        "/files/a.md:1: needle\n\
         [left out, could not be read or not a UTF-8 name: bad\u{FFFD}.md]"
    );
    assert_eq!(details["matches"], 1);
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

    // `find` with no path searches the conversation's own folder; it applies gitignore too.
    let workspace = dir.path().join("vfs/workspace");
    let mut own = std::fs::read_dir(workspace.join("conversations")).unwrap();
    let own = own.next().unwrap().unwrap().path();
    std::fs::rename(workspace.join("proj"), own.join("proj")).unwrap();
    let call = tool_call_sse("find", &json!({"pattern": "*.txt"}));
    let (text, _) = one_call(dir.path(), &call).await;
    assert_eq!(text, "proj/open.txt");
    let call = tool_call_sse("ls", &json!({"path": "proj"}));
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
async fn a_match_past_the_first_megabyte_is_found_and_a_binary_file_named() {
    let dir = tempfile::tempdir().unwrap();
    let big = format!("{}needle\n", "hay\n".repeat(400_000));
    put(dir.path(), "/files/big.txt", big.as_bytes());
    let (text, _) = one_call(dir.path(), TOOL_GREP).await;
    assert_eq!(text, "/files/big.txt:400001: needle");

    std::fs::remove_file(dir.path().join("vfs/files/big.txt")).unwrap();
    put(dir.path(), "/files/bin.dat", b"needle\0");
    let (text, _) = one_call(dir.path(), TOOL_GREP).await;
    assert_eq!(
        text,
        "No matches found\n[not searched, binary: /files/bin.dat]"
    );
}

/// A line over 32 MiB is not searched and is named; the rest of the file is searched.
#[tokio::test]
async fn a_line_over_32_mib_is_named_and_the_rest_searched() {
    let dir = tempfile::tempdir().unwrap();
    let mut text = vec![b'x'; (32 << 20) + 1];
    text.extend_from_slice(b"\nneedle\n");
    put(dir.path(), "/files/long.txt", &text);
    let (text, _) = one_call(dir.path(), TOOL_GREP).await;
    assert_eq!(
        text,
        "/files/long.txt:2: needle\n\
         [not searched, lines over 32MB (the first in each file): /files/long.txt:1]"
    );
}

/// `/shared` asks like any other fs read (1c-R10): a picked tree grants read on its own prefix
/// only (as `App::add_shared_tree`), so a grep of `/shared` parks on a card. Approved, grep
/// walks the provider's tree with `listDir` (it has no `listFiles`).
#[tokio::test]
async fn shared_listing_asks() {
    let dir = tempfile::tempdir().unwrap();
    let tree = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tree.path().join("sub")).unwrap();
    std::fs::write(tree.path().join("a.txt"), "needle\n").unwrap();
    std::fs::write(tree.path().join("sub/b.txt"), "hay\nneedle\n").unwrap();
    let fs = Arc::new(DirSharedFs::new());
    fs.add_tree("t", tree.path().to_path_buf());
    let call = tool_call_sse("grep", &json!({"pattern": "needle", "path": "/shared"}));
    // Then a find in the tree: the walk's entries filtered by `vfs_glob_match`.
    let find = tool_call_sse("find", &json!({"pattern": "*.txt", "path": "/shared/t"}));
    let scripts = [&call, HELLO, &find, HELLO]
        .into_iter()
        .map(script)
        .collect();
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.shared = Some(fs);
    let agent = start_with(cfg).await;
    agent
        .grants()
        .set(GrantSpec {
            verb: pidroid_core::broker::path::Verb::Read,
            path: pidroid_core::broker::path::parse("/fs/shared/t").unwrap(),
            matching: pidroid_core::broker::path::Match::Prefix,
            mode: Mode::Allow,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();
    let outcome = within("submit", agent.submit("search shared", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "grep");
    assert_eq!(pending[0].request.to_string(), "read /fs/shared");
    assert!(
        pending[0].description.contains("/shared"),
        "{:?}",
        pending[0]
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "/shared/t/a.txt:1: needle\n/shared/t/sub/b.txt:2: needle"
    );
    let outcome = within("submit", agent.submit("find shared", "r2", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let results = tool_results(&agent).await;
    assert_eq!(results.last().unwrap(), "a.txt\nsub/b.txt");
    within("close", agent.close()).await.unwrap();
}

/// F15 for globs: `*a` x12 then `b` (seconds under a backtracking matcher such as a JS
/// `RegExp`) against a 50-character name, as `find`'s pattern and `grep`'s glob, answers
/// promptly in Rust's `globset`, with no runtime restart. A malformed glob is an error result.
#[tokio::test]
async fn glob_backtracking_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let name = "a".repeat(50);
    put(dir.path(), &format!("/workspace/{name}"), b"x\n");
    let glob = format!("{}b", "*a".repeat(12));
    let calls = [
        tool_call_sse("find", &json!({"pattern": glob})),
        tool_call_sse("grep", &json!({"pattern": "x", "glob": glob})),
        tool_call_sse("find", &json!({"pattern": "a["})),
    ];
    let scripts = calls
        .iter()
        .flat_map(|c| [script(c), script(HELLO)])
        .collect();
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let agent = start(dir.path(), &server).await;
    for (i, id) in ["r1", "r2", "r3"].into_iter().enumerate() {
        let started = Instant::now();
        let outcome = within("submit", agent.submit("search", id, None))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Answered, "call {i}");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "call {i} took {:?}",
            started.elapsed()
        );
    }
    let results = tool_results(&agent).await;
    assert_eq!(results[0], "No files found matching pattern");
    assert_eq!(results[1], "No matches found");
    assert!(results[2].contains("Invalid glob:"), "{}", results[2]);
    assert!(!agent.debug_runtime_restarted().await);
    within("close", agent.close()).await.unwrap();
}

/// F15: patterns that backtrack exponentially (or quadratically) under a backtracking engine
/// answer promptly, with no CPU-budget trip and no runtime restart: matching runs in Rust's
/// linear-time `regex`.
#[tokio::test]
async fn backtracking_pattern_bounded() {
    let dir = tempfile::tempdir().unwrap();
    // `(a+)+$` on 30 `a`s then `b`: about 2^30 steps for a backtracking engine.
    put(
        dir.path(),
        "/files/evil.txt",
        format!("{}b\n", "a".repeat(30)).as_bytes(),
    );
    // `.*x.*y.*z` over 1 MiB of 499-character lines that never hold a `z`.
    let line = format!("{}y\n", "x".repeat(498));
    put(
        dir.path(),
        "/files/big.txt",
        line.repeat(1024 * 1024 / line.len()).as_bytes(),
    );
    let calls = [
        tool_call_sse(
            "grep",
            &json!({"pattern": "(a+)+$", "path": "/files/evil.txt"}),
        ),
        tool_call_sse(
            "grep",
            &json!({"pattern": ".*x.*y.*z", "path": "/files/big.txt"}),
        ),
    ];
    let scripts = calls
        .iter()
        .flat_map(|c| [script(c), script(HELLO)])
        .collect();
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let agent = start(dir.path(), &server).await;
    for (i, id) in ["r1", "r2"].into_iter().enumerate() {
        let started = Instant::now();
        let outcome = within("submit", agent.submit("search", id, None))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Answered, "call {i}");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "call {i} took {:?}",
            started.elapsed()
        );
    }
    let results = tool_results(&agent).await;
    assert_eq!(results, vec!["No matches found", "No matches found"]);
    // Neither call tripped the CPU budget: the runtime was never replaced.
    assert!(!agent.debug_runtime_restarted().await);
    within("close", agent.close()).await.unwrap();
}

/// A pattern the `regex` crate refuses is an error result the model can repair.
#[tokio::test]
async fn invalid_pattern_is_error() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "/files/a.txt", b"x\n");
    let call = tool_call_sse("grep", &json!({"pattern": "(", "path": "/files"}));
    let (text, _) = one_call(dir.path(), &call).await;
    assert!(text.contains("Invalid regex:"), "{text}");
}
