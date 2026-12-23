//! `pidroid:device` (plan 1d Task 9; Phase 6a Task 4): the `device_call` host function on the
//! declared sources (`{ext, call?, abortId?, path, args}`, `args.op` naming the op), the device
//! built-in's `share` and `notify` tools, their approval cards (F4), the agent-notification
//! rules (F10), the rate per source and the typed errors (B46, P29): every failure is
//! `DeviceError ` and the JSON `{code, …}`, with no sentence. The provider is a
//! [`RecordingDevice`], which records each call and answers `{"shown": "activity"}`.

use crate::common;

use common::{script, spec, tool_call_sse, tool_results, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{end_task, gate, test_config};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{ApprovalAnswer, ApprovalId, GrantScope, ManualClock};
use pidroid_core::device::RecordingDevice;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// 2026-11-27 12:00 UTC.
const NOON: u64 = 1_795_780_800_000;
const HOUR_MS: u64 = 3_600_000;

/// The model server: each of `calls` (a tool name and its input) answered by the hello fixture.
async fn model(calls: &[(&str, Value)]) -> ScriptedServer {
    let scripts = calls
        .iter()
        .flat_map(|(tool, input)| [script(&tool_call_sse(tool, input)), script(HELLO)])
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// The test config with `device`.
fn config_with(dir: &Path, model: &ScriptedServer, device: Arc<RecordingDevice>) -> AgentConfig {
    let mut cfg = test_config(dir, &model.origin());
    cfg.device = Some(device);
    cfg
}

/// The test config with a [`RecordingDevice`], returned too.
fn config(dir: &Path, model: &ScriptedServer) -> (AgentConfig, Arc<RecordingDevice>) {
    let device = Arc::new(RecordingDevice::default());
    (config_with(dir, model, device.clone()), device)
}

async fn start(cfg: AgentConfig) -> Agent {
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

/// `device_call` with `args` (`ext` defaults to `device`): the result's JSON, or the error.
async fn device_call(agent: &Agent, mut args: Value) -> Result<Value, String> {
    if args.get("ext").is_none() {
        args["ext"] = json!("device");
    }
    agent
        .debug_host_call("device_call", Message::json(args.to_string()))
        .await
        .map(|m| serde_json::from_str(&m.json).unwrap())
}

/// `device_call` on source `path` with `args` (`op` included).
async fn run(agent: &Agent, path: &str, args: Value) -> Result<Value, String> {
    device_call(agent, json!({"path": path, "args": args})).await
}

/// The typed error of a failed device call (P29): `DeviceError ` and its JSON, nothing else.
fn typed(err: &str) -> Value {
    let json = err
        .strip_prefix("DeviceError ")
        .unwrap_or_else(|| panic!("not a typed device error: {err}"));
    let v: Value = serde_json::from_str(json).unwrap_or_else(|e| panic!("{err}: {e}"));
    assert!(v["code"].is_string(), "{err}");
    v
}

/// The code of a failed device call's typed error.
fn code(err: &str) -> String {
    typed(err)["code"].as_str().unwrap().to_owned()
}

fn calls(device: &RecordingDevice) -> Vec<(String, String, Value)> {
    device.calls.lock().unwrap().clone()
}

fn post() -> Value {
    json!({"op": "post", "title": "t", "text": "x"})
}

#[tokio::test]
async fn notify_runs_without_card() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let out = run(&agent, "/device/notify", post()).await.unwrap();
    assert_eq!(out, json!({"shown": "activity"}));
    assert_eq!(
        calls(&device),
        vec![(
            "/device/notify".to_string(),
            "post".to_string(),
            json!({"title": "t", "text": "x"})
        )]
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// The `notify` tool posts with its own conversation, so a tap opens it.
#[tokio::test]
async fn notify_tool_passes_its_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[("notify", json!({"title": "Done", "text": "All\nset"}))]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let outcome = within("submit", agent.submit("tell me", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(
        calls(&device),
        vec![(
            "/device/notify".to_string(),
            "post".to_string(),
            json!({"title": "Done", "text": "All\nset", "conversationId": "2"})
        )]
    );
    let results = tool_results(&agent).await;
    // The tool returns the op's value as data (B47).
    assert_eq!(results.last().unwrap(), "{\n \"shown\": \"activity\"\n}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn share_asks_with_args_on_card() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[("share", json!({"path": "/files/a.txt"}))]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    std::fs::write(dir.path().join("vfs/files/a.txt"), "hello").unwrap();
    let outcome = within("submit", agent.submit("share it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    assert!(
        calls(&device).is_empty(),
        "nothing shared before the answer"
    );
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "share");
    assert_eq!(
        card_details(&pending[0].request, None),
        vec![("path".to_string(), "/files/a.txt".to_string())]
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let recorded = calls(&device);
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    let (source, op, args) = &recorded[0];
    assert_eq!((source.as_str(), op.as_str()), ("/device/share", "share"));
    let real = args["realPath"].as_str().unwrap();
    assert!(real.ends_with("vfs/files/a.txt"), "{real}");
    assert_eq!(args["mime"], "text/plain");
    assert_eq!(args["name"], "a.txt");
    assert_eq!(args.as_object().unwrap().len(), 3, "{args}");
    let results = tool_results(&agent).await;
    assert_eq!(results.last().unwrap(), "{\n \"shown\": \"activity\"\n}");
    // The lease ended with the call.
    let again = run(
        &agent,
        "/device/share",
        json!({"op": "share", "path": "/files/a.txt"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        typed(&again),
        json!({"code": "capability_required", "verb": "call", "path": "/device/share"})
    );
    within("close", agent.close()).await.unwrap();
}

/// F4: the title is card-safe; long text is cut on the card.
#[tokio::test]
async fn share_text_card_safe() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let bidi = json!({"op": "share", "text": "hi", "title": "a\u{202E}b"});
    let err = run(&agent, "/device/share", bidi).await.unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "title", "rule": "text"})
    );
    let verdict = gate(
        &agent,
        "t1",
        json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "text": "hi", "title": "a\u{202E}b"}}]),
    )
    .await;
    assert_eq!(verdict["verdict"], "invalid", "{verdict}");
    // A line break in the title is shown as a space.
    let text = "x".repeat(2000);
    let asked = gate(
        &agent,
        "t2",
        json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "text": text, "title": "a\nb"}}]),
    )
    .await;
    assert_eq!(asked["verdict"], "ask", "{asked}");
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        card_details(&pending[0].request, None),
        vec![
            ("title".to_string(), "a b".to_string()),
            (
                "text".to_string(),
                format!("{}… (2000 characters)", "x".repeat(500))
            ),
        ]
    );
    // Over 100 KB of text is refused.
    let big = "y".repeat(100 * 1024 + 1);
    let err = run(&agent, "/device/share", json!({"op": "share", "text": big}))
        .await
        .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "text", "rule": "text"})
    );
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// F10: an agent notification cannot pose as PiDroid's own.
#[tokio::test]
async fn notify_title_cannot_pose() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    for title in ["PiDroid asks: write", "pidroid", "  PIDROID needs you"] {
        let err = run(
            &agent,
            "/device/notify",
            json!({"op": "post", "title": title, "text": "x"}),
        )
        .await
        .unwrap_err();
        assert_eq!(
            typed(&err),
            json!({"code": "invalid_args", "arg": "title", "rule": "text"}),
            "{title}"
        );
    }
    for (args, arg) in [
        (json!({"title": "t".repeat(101), "text": "x"}), "title"),
        (json!({"title": "t", "text": "x".repeat(1001)}), "text"),
        (
            json!({"title": "t", "text": "x", "conversationId": "../x"}),
            "conversationId",
        ),
        (json!({"title": "t", "text": "x", "extra": 1}), "extra"),
        (json!({"title": "", "text": "x"}), "title"),
    ] {
        let mut args = args;
        args["op"] = json!("post");
        let err = run(&agent, "/device/notify", args).await.unwrap_err();
        assert_eq!(typed(&err)["arg"], arg, "{err}");
        assert_eq!(code(&err), "invalid_args");
    }
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn share_outside_mounts_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    for path in [
        "/extensions/x",
        "/resources/README.md",
        "/shared/t/a",
        "/files",
        "/files/../extensions/x",
    ] {
        let err = run(
            &agent,
            "/device/share",
            json!({"op": "share", "path": path}),
        )
        .await
        .unwrap_err();
        assert_eq!(
            typed(&err),
            json!({"code": "invalid_args", "arg": "path", "rule": "vfsFile"}),
            "{path}"
        );
    }
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A shared file that is not there, once the share is allowed: `invalid_args` on its path.
#[tokio::test]
async fn share_missing_file_typed() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let req = json!({"verb": "call", "path": "/device/share", "args": {"op": "share", "path": "/files/gone.txt"}});
    let lease = common::lease(&agent, "t1", req).await;
    let err = device_call(
        &agent,
        json!({"call": lease, "path": "/device/share", "args": {"op": "share", "path": "/files/gone.txt"}}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "path", "rule": "vfsFile"})
    );
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Values "Rate": notify runs 20 times an hour; the 21st is `rate_limited` until the oldest
/// leaves the window, and the window rolls.
#[tokio::test]
async fn notify_allowed_and_capped() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (mut cfg, device) = config(dir.path(), &model);
    let clock = Arc::new(ManualClock::new(NOON));
    cfg.clock = clock.clone();
    let agent = start(cfg).await;
    for _ in 0..20 {
        run(&agent, "/device/notify", post()).await.unwrap();
        clock.advance_ms(60_000);
    }
    let err = run(&agent, "/device/notify", post()).await.unwrap_err();
    // The oldest post (at noon) leaves the window an hour later: 40 minutes from now.
    assert_eq!(
        typed(&err),
        json!({"code": "rate_limited", "source": "/device/notify", "retryAfterMs": 40 * 60_000})
    );
    assert_eq!(calls(&device).len(), 20);
    // The window rolls: an hour after the first post, one more fits.
    clock.set_ms(NOON + HOUR_MS);
    run(&agent, "/device/notify", post()).await.unwrap();
    let err = run(&agent, "/device/notify", post()).await.unwrap_err();
    assert_eq!(code(&err), "rate_limited");
    assert!(typed(&err)["retryAfterMs"].as_u64().unwrap() > 0, "{err}");
    assert_eq!(calls(&device).len(), 21);
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 3: the hour window outlives the agent. 20 notifications, the agent stopped
/// and started again on the same config (its `RateWindows`), and the 21st is refused.
#[tokio::test]
async fn rate_window_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (mut cfg, device) = config(dir.path(), &model);
    let clock = Arc::new(ManualClock::new(NOON));
    cfg.clock = clock.clone();
    let agent = start(cfg.clone()).await;
    for _ in 0..20 {
        run(&agent, "/device/notify", post()).await.unwrap();
    }
    within("close", agent.close()).await.unwrap();
    clock.advance_ms(60_000);
    let agent = start(cfg).await;
    let err = run(&agent, "/device/notify", post()).await.unwrap_err();
    assert_eq!(code(&err), "rate_limited", "{err}");
    assert_eq!(calls(&device).len(), 20);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn no_provider_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    let err = run(&agent, "/device/notify", post()).await.unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "unsupported", "source": "/device/notify"})
    );
    within("close", agent.close()).await.unwrap();
}

/// A path that names no source, and an op its source does not declare.
#[tokio::test]
async fn unknown_source_and_op_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    for path in ["/device/nope", "/device", "/fs/files/a", "device/notify"] {
        let err = run(&agent, path, post()).await.unwrap_err();
        assert_eq!(
            typed(&err),
            json!({"code": "invalid_args", "arg": "path", "rule": "source"}),
            "{path}"
        );
    }
    let err = device_call(&agent, json!({"args": post()}))
        .await
        .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "path", "rule": "required"})
    );
    for (args, rule) in [
        (
            json!({"op": "notify.post", "title": "t", "text": "x"}),
            "op",
        ),
        (json!({"op": "list"}), "op"),
        (json!({"title": "t", "text": "x"}), "required"),
        (json!({"op": 1, "title": "t", "text": "x"}), "op"),
    ] {
        let err = run(&agent, "/device/notify", args).await.unwrap_err();
        assert_eq!(
            typed(&err),
            json!({"code": "invalid_args", "arg": "op", "rule": rule}),
            "{err}"
        );
    }
    // An extension Rust did not load is refused too.
    let err = device_call(
        &agent,
        json!({"ext": "ghost", "path": "/device/notify", "args": post()}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "ext", "rule": "unknown"})
    );
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// B18: the op is `args.op`; the old shape's top-level `op` is refused, with or without a path.
#[tokio::test]
async fn old_op_field_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    for call in [
        json!({"op": "notify.post", "args": {"title": "t", "text": "x"}}),
        json!({"op": "post", "path": "/device/notify", "args": {"title": "t", "text": "x"}}),
        json!({"op": "post", "path": "/device/notify", "args": post()}),
    ] {
        let err = device_call(&agent, call).await.unwrap_err();
        assert_eq!(
            typed(&err),
            json!({"code": "invalid_args", "arg": "op", "rule": "unknown"})
        );
    }
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// P8: `device_call` runs only `call` ops; a read op (the test source's) is refused.
#[tokio::test]
async fn read_op_through_call_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let item = path::parse("/device/test-items/2").unwrap();
    agent
        .grants()
        .set(spec(Verb::Read, item, Mode::Allow, GrantScope::Always))
        .unwrap();
    for args in [
        json!({"op": "entry", "item": "2", "entry": "7"}),
        json!({"op": "list"}),
    ] {
        let err = run(&agent, "/device/test-items", args).await.unwrap_err();
        assert_eq!(
            typed(&err),
            json!({"code": "invalid_args", "arg": "op", "rule": "verb"})
        );
    }
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Kotlin has no handler for the source: `unsupported {source}`.
#[tokio::test]
async fn missing_handler_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let device = Arc::new(
        RecordingDevice::default()
            .with_source("/device/notify", |_, _| r#"{"error":"unsupported"}"#.into()),
    );
    let agent = start(config_with(dir.path(), &model, device.clone())).await;
    let err = run(&agent, "/device/notify", post()).await.unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "unsupported", "source": "/device/notify"})
    );
    // Kotlin was asked once; another source still answers.
    assert_eq!(calls(&device).len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// A rule broken: `invalid_args` naming the argument and the rule.
#[tokio::test]
async fn bad_args_typed() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let err = run(
        &agent,
        "/device/share",
        json!({"op": "share", "path": "/files/a.txt", "text": "x"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "path", "rule": "oneOf"})
    );
    let err = run(
        &agent,
        "/device/share",
        json!({"op": "share", "title": "t", "path": "/files/a"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "title", "rule": "together"})
    );
    let err = run(&agent, "/device/open", json!({"op": "open", "url": "x/y"}))
        .await
        .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "url", "rule": "uri"})
    );
    let err = device_call(&agent, json!({"path": "/device/share", "args": "x"}))
        .await
        .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "invalid_args", "arg": "args", "rule": "object"})
    );
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A deny grant refuses `capability_denied`; a request that asks with no call to ask on is
/// `capability_required`. Both name the verb and the path the grant would cover.
#[tokio::test]
async fn denied_and_required_typed() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let share = json!({"op": "share", "text": "hi"});
    let err = run(&agent, "/device/share", share.clone())
        .await
        .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "capability_required", "verb": "call", "path": "/device/share"})
    );
    // A templated op names its filled path.
    let err = run(
        &agent,
        "/device/open",
        json!({"op": "open", "url": "https://a.example/x?q=1"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "capability_required", "verb": "call", "path": "/device/open/https/example.a/x"})
    );
    let root = path::parse("/device/share").unwrap();
    agent
        .grants()
        .set(spec(Verb::Call, root, Mode::Deny, GrantScope::Always))
        .unwrap();
    let err = run(&agent, "/device/share", share).await.unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "capability_denied", "verb": "call", "path": "/device/share"})
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// The reply is checked against `shown.json`: another `shown` is `device_error`.
#[tokio::test]
async fn reply_breaking_shown_schema() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let device = Arc::new(
        RecordingDevice::default()
            .with_source("/device/notify", |_, _| r#"{"shown":"x"}"#.into())
            .with_source("/device/share", |_, _| "not json".into()),
    );
    let agent = start(config_with(dir.path(), &model, device.clone())).await;
    let err = run(&agent, "/device/notify", post()).await.unwrap_err();
    let e = typed(&err);
    assert_eq!(e["code"], "device_error", "{err}");
    assert!(
        e["detail"].as_str().unwrap().contains("shown.json"),
        "{err}"
    );
    assert_eq!(e.as_object().unwrap().len(), 2, "{err}");
    // A Kotlin error is data: its text in `detail`, cut to 500 characters.
    let long = "e".repeat(800);
    let device = Arc::new(
        RecordingDevice::default().with_source("/device/notify", move |_, _| {
            json!({ "error": long.clone() }).to_string()
        }),
    );
    within("close", agent.close()).await.unwrap();
    let agent = start(config_with(dir.path(), &model, device)).await;
    let err = run(&agent, "/device/notify", post()).await.unwrap_err();
    assert_eq!(
        typed(&err),
        json!({"code": "device_error", "detail": "e".repeat(500)})
    );
    within("close", agent.close()).await.unwrap();
}

/// Share is Once only: a 1 hour or Always answer on its card is refused; Once runs.
#[tokio::test]
async fn share_once_only() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let req =
        json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "text": "hi"}}]);
    let asked = gate(&agent, "t1", req.clone()).await;
    let id = ApprovalId(asked["approvalId"].as_str().unwrap().to_string());
    for scope in [GrantScope::OneHour, GrantScope::Always] {
        let res = agent
            .approvals()
            .answer(&id, ApprovalAnswer::Allow(scope))
            .await;
        assert!(res.is_err(), "{scope:?}: {res:?}");
    }
    let res = agent
        .approvals()
        .answer(&id, ApprovalAnswer::Deny(GrantScope::OneHour))
        .await;
    assert!(res.is_err(), "{res:?}");
    assert_eq!(agent.approvals().pending().unwrap().len(), 1);
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let allowed = gate(&agent, "t1", req).await;
    assert_eq!(allowed["verdict"], "allow", "{allowed}");
    let out = device_call(
        &agent,
        json!({"call": allowed["lease"], "path": "/device/share", "args": {"op": "share", "text": "hi"}}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"shown": "activity"}));
    assert_eq!(calls(&device).len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// `/device/open`: Always on an `https` link mints its origin's prefix, so a second link on
/// that origin runs with no card; Always on a `mailto:` link covers only that URI.
#[tokio::test]
async fn open_by_origin() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let open = |url: &str| json!({"op": "open", "url": url});
    for (task, url) in [("t1", "https://a.example/x"), ("t2", "mailto:a@b")] {
        let asked = gate(
            &agent,
            task,
            json!([{"verb": "call", "path": "/device/open", "args": open(url)}]),
        )
        .await;
        let id = ApprovalId(asked["approvalId"].as_str().unwrap().to_string());
        agent
            .approvals()
            .answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
            .await
            .unwrap();
        end_task(&agent, task).await;
    }
    for url in [
        "https://a.example/y?z=1",
        "https://a.example/",
        "mailto:a@b",
    ] {
        let out = run(&agent, "/device/open", open(url)).await.unwrap();
        assert_eq!(out, json!({"shown": "activity"}), "{url}");
    }
    for url in ["https://b.example/", "http://a.example/y", "mailto:c@d"] {
        let err = run(&agent, "/device/open", open(url)).await.unwrap_err();
        assert_eq!(code(&err), "capability_required", "{url}: {err}");
    }
    assert!(agent.approvals().pending().unwrap().is_empty());
    let opened: Vec<(String, String, Value)> = calls(&device);
    assert_eq!(
        opened,
        [
            "https://a.example/y?z=1",
            "https://a.example/",
            "mailto:a@b"
        ]
        .map(|u| (
            "/device/open".to_string(),
            "open".to_string(),
            json!({"url": u})
        ))
        .to_vec()
    );
    within("close", agent.close()).await.unwrap();
}

/// pi-durable README "Signals": a key that already served a wait ends the call `invalid_park`.
/// After a `share` approval was answered `Allow(Once)` and its lease ended, the same task asking
/// again parks on a new approval id.
#[tokio::test]
async fn reask_mints_new_approval_id() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let req =
        json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "text": "hi"}}]);
    let first = gate(&agent, "t1", req.clone()).await;
    let id1 = first["approvalId"].as_str().unwrap().to_string();
    // Asked again before an answer: the same approval.
    assert_eq!(gate(&agent, "t1", req.clone()).await, first);
    agent
        .approvals()
        .answer(
            &ApprovalId(id1.clone()),
            ApprovalAnswer::Allow(GrantScope::Once),
        )
        .await
        .unwrap();
    let allowed = gate(&agent, "t1", req.clone()).await;
    assert_eq!(allowed["verdict"], "allow", "{allowed}");
    let shared = json!({"call": allowed["lease"], "path": "/device/share", "args": {"op": "share", "text": "hi"}});
    device_call(&agent, shared.clone()).await.unwrap();
    end_task(&agent, "t1").await;
    let err = device_call(&agent, shared).await.unwrap_err();
    assert_eq!(code(&err), "capability_required", "{err}");
    let second = gate(&agent, "t1", req).await;
    assert_eq!(second["verdict"], "ask", "{second}");
    let id2 = second["approvalId"].as_str().unwrap();
    assert_ne!(id2, id1, "a key that served a wait is never asked again");
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id.0, id2);
    assert_eq!(calls(&device).len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// Preflight F2 (plan 2c Task 4): a device action of a live call that declared nothing asks on
/// the call's card and waits; once allowed it runs. Nothing runs before the answer.
#[tokio::test]
async fn device_share_asks_then_runs() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let live = gate(&agent, "t1", json!([])).await;
    assert_eq!(live["verdict"], "allow", "{live}");
    let shared = json!({"call": live["lease"], "path": "/device/share", "args": {"op": "share", "text": "hi"}});
    let answer = async {
        let card = within("a card", async {
            loop {
                if let Some(card) = agent.approvals().pending().unwrap().pop() {
                    return card;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            calls(&device).is_empty(),
            "nothing shared before the answer"
        );
        agent
            .approvals()
            .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
        card
    };
    let (out, card) = tokio::join!(within("share", device_call(&agent, shared)), answer);
    out.unwrap();
    assert_eq!((card.task_id.as_str(), card.tool.as_str()), ("t1", "write"));
    assert_eq!(
        card_details(&card.request, None),
        vec![("text".to_string(), "hi".to_string())]
    );
    let recorded = calls(&device);
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(
        recorded[0],
        (
            "/device/share".to_string(),
            "share".to_string(),
            json!({"text": "hi"})
        )
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}
