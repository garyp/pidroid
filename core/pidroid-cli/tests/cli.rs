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

/// A turn that parks on an approval prints its transcript, then `{"status":"parked"}`, and
/// exits 3.
#[tokio::test(flavor = "multi_thread")]
async fn parked_turn_says_so() {
    const TOOL_WRITE: &str =
        include_str!("../../pidroid-core/tests/fixtures/anthropic_tool_write.sse");
    let mut steps: Vec<Step> = TOOL_WRITE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    let server = ScriptedServer::start(vec![("/v1/messages", vec![steps])]).await;
    let dir = tempfile::tempdir().unwrap();
    let args = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "--origin-rewrite".into(),
        server.origin(),
        "turn".into(),
        "write it".into(),
    ];
    let out = cli("test-key", args).await;
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = lines(&out);
    assert_eq!(
        out.first(),
        Some(&json!({"role": "user", "text": "write it"}))
    );
    assert_eq!(out.last(), Some(&json!({"status": "parked"})));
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

/// Runs the CLI with `env` set and `stdin` piped in.
async fn cli_with(env: Vec<(&'static str, String)>, stdin: &str, args: Vec<String>) -> Output {
    let stdin = stdin.to_string();
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let mut child = Command::new(env!("CARGO_BIN_EXE_pidroid-cli"))
            .env_remove("PIDROID_PASSPHRASE")
            .envs(env)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap()
}

/// `export`, then `restore` previewed (no `--yes`: nothing changes) and confirmed.
#[tokio::test(flavor = "multi_thread")]
async fn export_then_restore() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    let dest = dir.path().join("dest");
    let archive = dir.path().join("out.age").display().to_string();
    let data = |d: &std::path::Path| vec!["--data".to_string(), d.display().to_string()];

    let mut args = data(&src);
    args.extend(["--origin-rewrite".into(), server.origin()]);
    args.extend(["turn".into(), "hello".into()]);
    assert!(cli("test-key", args).await.status.success());

    let mut args = data(&src);
    args.extend(["export".into(), archive.clone()]);
    let pass = vec![("PIDROID_PASSPHRASE", "test-pass".to_string())];
    let out = cli_with(pass, "", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(lines(&out)[0]["bytes"].as_u64().unwrap() > 0);

    let mut args = data(&dest);
    args.extend(["restore".into(), archive.clone()]);
    let out = cli_with(vec![], "test-pass\n", args.clone()).await;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--yes"));
    assert_eq!(lines(&out)[0]["grants"], json!([]));
    assert!(!dest.exists(), "a preview changes nothing");

    let out = cli_with(vec![], "wrong\n", {
        let mut a = args.clone();
        a.push("--yes".into());
        a
    })
    .await;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("wrong passphrase"));

    args.push("--yes".into());
    let out = cli_with(vec![], "test-pass\n", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dest.join("db/harness.db").is_file());

    let mut args = data(&dest);
    args.extend(["--origin-rewrite".into(), server.origin(), "resume".into()]);
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        lines(&out),
        vec![
            json!({"role": "user", "text": "hello"}),
            json!({"role": "assistant", "text": "Hello there."}),
        ]
    );
}
