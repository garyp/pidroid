//! A headless Anthropic turn through Pi Durable, against a mocked SSE server (Task 8).

use std::time::{Duration, Instant};

use pidroid_core::agent::{Agent, AgentConfig, AgentError};
use pidroid_core::runtime::RuntimeLimits;
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("fixtures/anthropic_hello.sse");

/// The fixture as one `Chunk` per SSE event, then `End`.
fn hello_script() -> Vec<Step> {
    let mut steps: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    assert_eq!(steps.len(), 7, "fixture has 7 events");
    steps.push(Step::End);
    steps
}

async fn hello_server() -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![hello_script()])]).await
}

fn config(dir: &std::path::Path, server: &ScriptedServer, api_key: &str) -> AgentConfig {
    AgentConfig {
        data_dir: dir.to_path_buf(),
        api_key: api_key.into(),
        anthropic_origin_rewrite: Some(server.origin()),
        limits: RuntimeLimits::default(),
    }
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

#[tokio::test]
async fn turn_completes() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let t0 = Instant::now();
    let agent = within(
        "start",
        Agent::start(config(dir.path(), &server, "test-key")),
    )
    .await
    .unwrap();
    let booted = t0.elapsed();
    let t1 = Instant::now();
    within("submit", agent.submit("hello", "r1")).await.unwrap();
    eprintln!("boot {booted:?}, turn {:?}", t1.elapsed());

    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1, "one model request");
    assert_eq!(reqs[0].path, "/v1/messages");
    let key: Vec<&str> = reqs[0]
        .headers
        .iter()
        .filter(|(k, _)| k == "x-api-key")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(key, vec!["test-key"]);
}

#[tokio::test]
async fn submit_idempotent() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(config(dir.path(), &server, "test-key")),
    )
    .await
    .unwrap();
    within("submit 1", agent.submit("hello", "r1"))
        .await
        .unwrap();
    within("submit 2", agent.submit("hello", "r1"))
        .await
        .unwrap();

    let transcript = within("transcript", agent.transcript()).await.unwrap();
    let users = transcript.iter().filter(|(r, _)| r == "user").count();
    assert_eq!(users, 1, "{transcript:?}");
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    assert_eq!(server.requests().len(), 1, "one model request");
}

#[tokio::test]
async fn missing_key() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let res = Agent::start(config(dir.path(), &server, "")).await;
    assert!(
        matches!(res, Err(AgentError::MissingApiKey)),
        "{:?}",
        res.err()
    );
    assert!(server.requests().is_empty());
}
