//! The CLI as the trusted UI's stand-in: approvals, grants, secrets, audit and notices.

mod common;

use std::path::Path;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use common::{pidroid_cli, store_default};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("../../pidroid-core/tests/fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("../../pidroid-core/tests/fixtures/anthropic_tool_write.sse");

fn script(fixture: &str) -> Vec<Step> {
    fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect()
}

fn done(mut steps: Vec<Step>) -> Vec<Step> {
    steps.push(Step::End);
    steps
}

/// Runs the CLI off the async runtime (so the mock keeps serving) with `stdin` piped in.
async fn cli_in(data: &Path, args: &[&str], stdin: &str) -> Output {
    let mut all = vec!["--data".to_string(), data.display().to_string()];
    all.extend(args.iter().map(|s| s.to_string()));
    let stdin = stdin.to_string();
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let mut child = pidroid_cli()
            .env("ANTHROPIC_API_KEY", "test-key")
            .args(all)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A command that fails before reading stdin closes the pipe early; that is not a test error.
        if let Err(e) = child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
        }
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap()
}

async fn cli(data: &Path, args: &[&str]) -> Output {
    cli_in(data, args, "").await
}

fn lines(bytes: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn ok(out: &Output) {
    assert!(out.status.success(), "{:?}: {}", out.status, stderr(out));
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_approval_roundtrip() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![done(script(TOOL_WRITE)), done(script(HELLO))],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    store_default(dir.path());
    let data = dir.path();
    let origin = server.origin();

    let out = cli(data, &["--origin-rewrite", &origin, "turn", "write it"]).await;
    assert_eq!(out.status.code(), Some(3), "parked: {}", stderr(&out));
    assert_eq!(
        lines(&out.stdout).last(),
        Some(&json!({"status": "parked"}))
    );
    let on_stderr = lines(&out.stderr);
    assert_eq!(on_stderr.len(), 1, "pending approvals: {}", stderr(&out));

    let out = cli(data, &["approvals", "list"]).await;
    ok(&out);
    let pending = lines(&out.stdout);
    assert_eq!(pending.len(), 1, "{pending:?}");
    let card = &pending[0];
    assert_eq!(card, &on_stderr[0], "stderr shows the same card");
    assert_eq!(card["verb"], "write");
    assert_eq!(card["path"], "/fs/files/notes.md");
    assert_eq!(card["args"], json!({}));
    assert!(card["description"]
        .as_str()
        .unwrap()
        .contains("/files/notes.md"));
    assert!(card.get("agentSays").is_some(), "{card}");
    let id = card["id"].as_str().unwrap().to_string();

    let out = cli(data, &["approvals", "answer", &id, "allow"]).await;
    ok(&out);
    let out = cli(data, &["approvals", "answer", &id, "allow"]).await;
    assert!(!out.status.success(), "answered twice");
    assert!(
        stderr(&out).contains("already answered"),
        "{}",
        stderr(&out)
    );

    let out = cli(data, &["approvals", "list"]).await;
    ok(&out);
    assert!(lines(&out.stdout).is_empty());

    let out = cli(data, &["--origin-rewrite", &origin, "resume"]).await;
    ok(&out);
    let transcript = lines(&out.stdout);
    assert_eq!(
        transcript.last(),
        Some(&json!({"role": "assistant", "text": "Hello there."})),
        "{transcript:?}"
    );
    assert!(std::fs::read_to_string(data.join("vfs/files/notes.md")).is_ok_and(|s| s == "hi"));

    let out = cli(data, &["audit", "--limit", "50"]).await;
    ok(&out);
    let kinds: Vec<_> = lines(&out.stdout)
        .iter()
        .map(|r| r["kind"].as_str().unwrap().to_string())
        .collect();
    assert!(kinds.iter().any(|k| k == "ApprovalAnswered"), "{kinds:?}");
    let out = cli(data, &["audit", "--limit", "1"]).await;
    ok(&out);
    assert_eq!(lines(&out.stdout).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn core_only_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    // No resource path names the core's own state: `/core` is not a namespace root.
    let out = cli(data, &["grants", "set", "read", "/core/grants", "allow"]).await;
    assert!(!out.status.success());
    assert!(stderr(&out).contains("invalid path"), "{}", stderr(&out));

    let out = cli(data, &["grants", "list"]).await;
    ok(&out);
    assert!(lines(&out.stdout).is_empty(), "no grant row is written");
}

/// `grants set`, `list` and `revoke`: a grant covers a resource path and what is below it
/// (`--exact`: the path only); ask and deny only at a family root.
#[tokio::test(flavor = "multi_thread")]
async fn grants_set_list_revoke() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let out = cli(data, &["grants", "set", "write", "/fs/files/proj", "allow"]).await;
    ok(&out);
    let id = lines(&out.stdout)[0]["id"].as_i64().unwrap();
    ok(&cli(
        data,
        &["grants", "set", "read", "/net/https/example.a/", "deny"],
    )
    .await);

    for bad in [
        // Deny only at a family root.
        &["grants", "set", "write", "/fs/files/x", "deny"][..],
        &[
            "grants",
            "set",
            "write",
            "/fs/files",
            "allow",
            "--scope",
            "once",
        ][..],
        // A 1 hour grant comes only from an approval.
        &[
            "grants",
            "set",
            "write",
            "/fs/files",
            "allow",
            "--scope",
            "1h",
        ][..],
        // `write /fs/inbox` is a final deny by default.
        &["grants", "set", "write", "/fs/inbox/x", "allow"][..],
        // Not canonical: refused, never fixed.
        &["grants", "set", "write", "/fs/files/a/../b", "allow"][..],
        // A page is read or called, never written.
        &["grants", "set", "write", "/net/https/example.a/x", "allow"][..],
    ] {
        let out = cli(data, bad).await;
        assert!(!out.status.success(), "{bad:?} succeeded");
    }
    let out = cli(
        data,
        &[
            "grants",
            "set",
            "write",
            "/fs/files",
            "allow",
            "--scope",
            "once",
        ],
    )
    .await;
    assert!(
        stderr(&out).contains("approvals answer"),
        "{}",
        stderr(&out)
    );

    let out = cli(data, &["grants", "list"]).await;
    ok(&out);
    let grants = lines(&out.stdout);
    assert_eq!(grants.len(), 2, "{grants:?}");
    assert_eq!(grants[0]["id"], id);
    assert_eq!(grants[0]["verb"], "write");
    assert_eq!(grants[0]["path"], "/fs/files/proj");
    assert_eq!(grants[0]["match"], "prefix");
    assert_eq!(grants[0]["mode"], "allow");
    assert_eq!(grants[0]["scope"], "always");
    assert!(grants[0]["expiresMs"].is_null());
    assert_eq!(grants[1]["verb"], "read");
    assert_eq!(grants[1]["path"], "/net/https/example.a/");
    assert_eq!(grants[1]["mode"], "deny");
    assert_eq!(grants[1]["scope"], "always");

    ok(&cli(data, &["grants", "revoke", &id.to_string()]).await);
    let out = cli(data, &["grants", "list"]).await;
    assert_eq!(lines(&out.stdout).len(), 1);

    let out = cli(data, &["audit"]).await;
    ok(&out);
    let kinds: Vec<_> = lines(&out.stdout)
        .iter()
        .map(|r| r["kind"].as_str().unwrap().to_string())
        .collect();
    assert!(kinds.contains(&"GrantRevoked".to_string()), "{kinds:?}");
    let out = cli(data, &["notices"]).await;
    ok(&out);
    assert!(lines(&out.stdout).is_empty());
}

/// The value comes from stdin and is never printed.
#[tokio::test(flavor = "multi_thread")]
async fn secrets_from_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let set = [
        "secrets",
        "set",
        "openai",
        "--preset",
        "openai-completions",
        "--origin",
        "https://api.openai.example",
    ];
    let out = cli_in(data, &set, "test-secret-value\n").await;
    ok(&out);
    let out = cli_in(data, &set, "").await;
    assert!(!out.status.success(), "an empty value is refused");
    let out = cli_in(
        data,
        &[
            "secrets",
            "set",
            "x",
            "--preset",
            "nope",
            "--origin",
            "https://a.example",
        ],
        "v\n",
    )
    .await;
    assert!(!out.status.success(), "unknown preset");

    let out = cli(data, &["secrets", "list"]).await;
    ok(&out);
    let listed = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!listed.contains("test-secret-value"), "{listed}");
    assert_eq!(
        lines(&out.stdout),
        vec![json!({
            "name": "openai",
            "origins": ["https://api.openai.example"],
            "auths": [{"header": "authorization", "prefix": "Bearer "}],
            "method": "api_key",
            "kind": "api_key",
        })]
    );

    ok(&cli(data, &["secrets", "remove", "openai"]).await);
    let out = cli(data, &["secrets", "list"]).await;
    ok(&out);
    assert!(lines(&out.stdout).is_empty());
}

/// Kills the child if the test ends (or panics) while it still runs.
struct KillOnDrop(std::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_command_locked_while_running() {
    let mut stalled: Vec<Step> = script(HELLO).into_iter().take(3).collect();
    stalled.push(Step::Sleep(Duration::from_secs(30)));
    let server = ScriptedServer::start(vec![("/v1/messages", vec![stalled])]).await;
    let dir = tempfile::tempdir().unwrap();
    store_default(dir.path());
    let data = dir.path();
    let _turn = KillOnDrop(
        pidroid_cli()
            .env("ANTHROPIC_API_KEY", "test-key")
            .args(["--data", &data.display().to_string()])
            .args(["--origin-rewrite", &server.origin(), "turn", "hello"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let t0 = Instant::now();
    while server.requests().is_empty() {
        assert!(t0.elapsed() < Duration::from_secs(60), "no model request");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let out = cli(data, &["approvals", "list"]).await;
    assert!(!out.status.success());
    assert!(stderr(&out).contains("locked"), "{}", stderr(&out));
}
