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
