//! Observability and storage recovery (Task 16): the report ring, telemetry spans,
//! `restartLimit` and `storage_failed` recovery.

use crate::common;

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, AgentError, AgentState, SubmitOutcome};
use pidroid_core::policy::NoticeKind;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("fixtures/anthropic_hello.sse");

fn hello_script() -> Vec<Step> {
    let mut steps: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// A mock answering `n` model requests with the hello fixture.
async fn hello_server(n: usize) -> ScriptedServer {
    let scripts = (0..n).map(|_| hello_script()).collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(120), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish in time"))
}

/// Polls `agent.state()` until `pred` holds.
async fn until_state(agent: &Agent, what: &str, pred: impl Fn(&AgentState) -> bool) -> AgentState {
    within(what, async {
        loop {
            let s = agent.state();
            if pred(&s) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

fn fast_config(dir: &Path, server: &ScriptedServer) -> AgentConfig {
    let mut cfg = test_config(dir, &server.origin());
    cfg.storage_backoff = [
        Duration::from_millis(10),
        Duration::from_millis(20),
        Duration::from_millis(40),
    ];
    cfg
}

#[tokio::test]
async fn reports_ring() {
    let server = hello_server(0).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    for i in 1..=10_005 {
        let args = json!({"report": {"kind": "task_error", "n": i}});
        agent
            .debug_host_call("diag_report", Message::json(args.to_string()))
            .await
            .unwrap();
    }
    let reports = agent.reports(20_000).unwrap();
    assert_eq!(reports.len(), 10_000);
    // Newest first.
    assert_eq!(reports[0]["n"], json!(10_005));
    assert_eq!(reports.last().unwrap()["n"], json!(6));
    assert_eq!(agent.state(), AgentState::Running);
    agent.close().await.unwrap();
}

#[tokio::test]
async fn telemetry_spans_stored() {
    let server = hello_server(1).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();
    let db = rusqlite::Connection::open(dir.path().join("db/telemetry.db")).unwrap();
    let n: i64 = db
        .query_row("SELECT count(*) FROM telemetry_spans", [], |r| r.get(0))
        .unwrap();
    assert!(n >= 1, "{n} spans stored");
}

#[tokio::test]
async fn restart_limit_is_10() {
    let server = hello_server(0).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    let out = agent
        .debug_eval(r#"const m = await import("agent"); return m.settingsForTest().restartLimit;"#)
        .await
        .unwrap();
    assert_eq!(out, "10");
    agent.close().await.unwrap();
}

#[tokio::test]
async fn storage_recovers() {
    let server = hello_server(3).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    agent.debug_fail_storage_commits(2);
    // Each failing commit fails the Durable session (and the submit); the agent recovers.
    for n in 1..=2u8 {
        let state = fail_once(&agent, n.into()).await;
        assert_eq!(state, AgentState::Running);
        assert_eq!(
            agent.debug_storage_attempts(),
            n,
            "a boot does not reset it"
        );
    }
    let next = within("submit", agent.submit("hello again", "ok", None)).await;
    assert_eq!(next.unwrap(), SubmitOutcome::Answered);
    assert_eq!(agent.state(), AgentState::Running);
    assert_eq!(
        agent.debug_storage_attempts(),
        0,
        "reset by the first commit"
    );
    let kinds: Vec<Value> = agent
        .reports(100)
        .unwrap()
        .iter()
        .map(|r| r["kind"].clone())
        .collect();
    assert_eq!(
        kinds.iter().filter(|k| **k == "storage_failed").count(),
        2,
        "{kinds:?}"
    );
    within("close", agent.close()).await.unwrap();
}

/// Submits (failure `n`, 1-based) so that it fails, waits until the failure is counted (the
/// submit does not await its report), then waits for the agent to be `Running` again or
/// `Terminal`, and returns that state.
async fn fail_once(agent: &Agent, n: usize) -> AgentState {
    let res = within("submit", agent.submit("hello", &format!("r{n}"), None)).await;
    assert!(res.is_err(), "submit with failing storage: {res:?}");
    within("failure counted", async {
        while usize::from(agent.debug_storage_attempts()) < n
            && agent.state() == AgentState::Running
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    until_state(agent, "recovery", |s| {
        matches!(s, AgentState::Running | AgentState::Terminal(_))
    })
    .await
}

#[tokio::test]
async fn boot_without_commit_keeps_counting() {
    let server = hello_server(0).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    agent.debug_fail_storage_commits(u32::MAX);
    for n in 1..=3u8 {
        let state = fail_once(&agent, n as usize).await;
        assert_eq!(state, AgentState::Running, "reboot {n} completed");
        assert_eq!(agent.debug_storage_attempts(), n, "the count never resets");
    }
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn storage_terminal() {
    let server = hello_server(1).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    agent.debug_fail_storage_commits(u32::MAX);
    let mut state = AgentState::Running;
    for n in 1..=4 {
        state = fail_once(&agent, n).await;
        if matches!(state, AgentState::Terminal(_)) {
            break;
        }
    }
    assert!(matches!(state, AgentState::Terminal(_)), "{state:?}");
    assert_eq!(agent.debug_storage_attempts(), 3);
    let terminal: Vec<_> = agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::StorageTerminal)
        .collect();
    assert_eq!(terminal.len(), 1, "{terminal:?}");
    let res = agent.submit("hello", "after", None).await;
    assert!(matches!(res, Err(AgentError::Terminal(_))), "{res:?}");
    within("close", agent.close()).await.unwrap();

    let agent = within("restart", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    assert_eq!(agent.state(), AgentState::Running);
    let notices: Vec<Value> = agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::StorageTerminal)
        .map(|n| n.detail)
        .collect();
    assert_eq!(notices.len(), 1, "the notice stays until dismissed");
    assert_eq!(
        within("submit", agent.submit("hello", "fresh", None))
            .await
            .unwrap(),
        SubmitOutcome::Answered
    );
    within("close", agent.close()).await.unwrap();
}

/// Recovery boots whose commits fail too: each failed boot counts as an attempt (P7), and the
/// failure after the third attempt makes the agent terminal.
#[tokio::test]
async fn failed_recovery_boots_reach_terminal() {
    let server = hello_server(0).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(fast_config(dir.path(), &server)))
        .await
        .unwrap();
    agent.debug_fail_storage_commits_always(u32::MAX);
    let res = within("submit", agent.submit("hello", "r1", None)).await;
    assert!(res.is_err(), "submit with failing storage: {res:?}");
    let state = until_state(&agent, "terminal", |s| matches!(s, AgentState::Terminal(_))).await;
    assert!(matches!(state, AgentState::Terminal(_)), "{state:?}");
    assert_eq!(agent.debug_storage_attempts(), 3);
    let terminal: Vec<_> = agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::StorageTerminal)
        .collect();
    assert_eq!(terminal.len(), 1, "{terminal:?}");
    let res = agent.submit("hello", "after", None).await;
    assert!(matches!(res, Err(AgentError::Terminal(_))), "{res:?}");
    within("close", agent.close()).await.unwrap();
}
