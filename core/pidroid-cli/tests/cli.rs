//! The CLI end to end against a mocked Anthropic SSE server.

use std::process::{Command, Output};

use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("../../pidroid-core/tests/fixtures/anthropic_hello.sse");

async fn hello_server() -> ScriptedServer {
    let mut steps: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    ScriptedServer::start(vec![("/v1/messages", vec![steps])]).await
}

/// Runs the CLI off the async runtime, so the mock server keeps serving.
async fn cli(key: &str, args: Vec<String>) -> Output {
    let key = key.to_string();
    tokio::task::spawn_blocking(move || {
        Command::new(env!("CARGO_BIN_EXE_pidroid-cli"))
            .env("ANTHROPIC_API_KEY", key)
            .args(args)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}

fn lines(out: &Output) -> Vec<Value> {
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn turn_then_resume_print_transcript() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let base = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "--origin-rewrite".into(),
        server.origin(),
    ];
    let expected = vec![
        json!({"role": "user", "text": "hello"}),
        json!({"role": "assistant", "text": "Hello there."}),
    ];

    let mut args = base.clone();
    args.extend(["turn".into(), "hello".into()]);
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(lines(&out), expected);

    let mut args = base;
    args.push("resume".into());
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(lines(&out), expected, "resume reopens the same transcript");
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_key_fails() {
    let dir = tempfile::tempdir().unwrap();
    let args = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "turn".into(),
        "hello".into(),
    ];
    let out = cli("", args).await;
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no stored secret \"anthropic\""),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `budget` and `usage` are read-only and print the local day the budget counts in.
#[tokio::test(flavor = "multi_thread")]
async fn budget_and_usage() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let data = vec!["--data".to_string(), dir.path().display().to_string()];
    let mut base = data.clone();
    base.extend(["--origin-rewrite".into(), server.origin()]);

    let mut args = base.clone();
    args.extend(["turn".into(), "hello".into()]);
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let mut args = data;
    args.push("budget".into());
    let out = cli("", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let b = &lines(&out)[0];
    assert_eq!(b["requests"], 1, "{b}");
    assert!(b["bytes"].as_u64().unwrap() > 0, "{b}");
    assert_eq!(b["day"].as_str().unwrap().len(), 10, "{b}");
    assert_eq!(
        b["limits"],
        json!({"daily_requests": 1000, "daily_bytes": 1u64 << 30})
    );

    let mut args = base;
    args.push("usage".into());
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let u = &lines(&out)[0];
    assert_eq!(u["day"], b["day"]);
    assert!(
        u["usage"]["models"]["anthropic/claude-haiku-5-5"].is_object(),
        "{u}"
    );
    assert_eq!(server.requests().len(), 1, "usage sends no request");
}
