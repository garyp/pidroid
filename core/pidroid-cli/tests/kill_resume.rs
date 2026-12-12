//! The CLI killed mid-stream, then resumed: the turn completes exactly once (Review Focus 3).

mod common;

use std::process::{Child, Output, Stdio};
use std::time::{Duration, Instant};

use common::{pidroid_cli, store_default};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("../../pidroid-core/tests/fixtures/anthropic_hello.sse");

/// Longer than Durable's 1000 ms `persistWithinMs`, so the partial stream is committed.
const PERSIST_WAIT: Duration = Duration::from_millis(1500);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const RESUME_TIMEOUT: Duration = Duration::from_secs(60);

fn events() -> Vec<Step> {
    FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect()
}

/// Kills the child if the test ends (or panics) while it still runs.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs the CLI to completion, killing it after `timeout`.
fn run_bounded(args: &[String], timeout: Duration) -> Output {
    let mut child = pidroid_cli()
        .env("ANTHROPIC_API_KEY", "test-key")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pidroid-cli");
    let deadline = Instant::now() + timeout;
    // The output is a few short lines, well under the pipe buffer, so polling cannot deadlock.
    while child.try_wait().expect("try_wait").is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let out = child.wait_with_output().expect("collect output");
            panic!(
                "pidroid-cli {args:?} did not exit within {timeout:?}; stderr: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().expect("collect output")
}

#[tokio::test(flavor = "multi_thread")]
async fn killed_mid_stream_resumes_once() {
    let mut stalled: Vec<Step> = events().into_iter().take(3).collect(); // through "Hello"
    stalled.push(Step::Sleep(Duration::from_secs(10)));
    let mut full = events();
    full.push(Step::End);
    let server = ScriptedServer::start(vec![("/v1/messages", vec![stalled, full])]).await;
    let dir = tempfile::tempdir().unwrap();
    store_default(dir.path());
    let base = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "--origin-rewrite".into(),
        server.origin(),
    ];

    let mut turn_args = base.clone();
    turn_args.extend(["turn".into(), "hello".into()]);
    let mut turn = KillOnDrop(
        pidroid_cli()
            .env("ANTHROPIC_API_KEY", "test-key")
            .args(&turn_args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn pidroid-cli turn"),
    );

    let t0 = Instant::now();
    while server.requests().is_empty() {
        assert!(
            t0.elapsed() < REQUEST_TIMEOUT,
            "no model request within {REQUEST_TIMEOUT:?}"
        );
        assert!(
            turn.0.try_wait().unwrap().is_none(),
            "turn exited before its model request"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(PERSIST_WAIT).await;
    assert_eq!(server.requests().len(), 1, "one request before the kill");
    assert!(
        turn.0.try_wait().unwrap().is_none(),
        "turn finished on its own; the stream should still be stalled"
    );

    // std's `Child::kill` sends SIGKILL on Unix.
    turn.0.kill().expect("SIGKILL the turn");
    let status = turn.0.wait().unwrap();
    assert!(!status.success(), "killed turn: {status:?}");

    let mut resume_args = base;
    resume_args.push("resume".into());
    let out = tokio::task::spawn_blocking(move || run_bounded(&resume_args, RESUME_TIMEOUT))
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "resume failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines,
        vec![
            json!({"role": "user", "text": "hello"}),
            json!({"role": "assistant", "text": "Hello there."}),
        ]
    );
    assert_eq!(server.requests().len(), 2, "one retry after the kill");
}
