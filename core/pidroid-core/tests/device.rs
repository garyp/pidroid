//! `pidroid:device` (plan 1d Task 9): the `device_call` host function, the device built-in's
//! `share` and `notify` tools, their approval cards (F4), the agent-notification rules (F10) and
//! the `notify.post` rate cap. The provider is a [`RecordingDevice`], which records each call
//! and answers `{"shown": "activity"}`.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{end_task, gate, test_config};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::capability::card_fields;
use pidroid_core::broker::{ApprovalAnswer, ApprovalId, GrantScope, ManualClock};
use pidroid_core::device::RecordingDevice;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// 2026-11-27 12:00 UTC.
const NOON: u64 = 1_795_780_800_000;
const HOUR_MS: u64 = 3_600_000;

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

/// The model server: each of `calls` (a tool name and its input) answered by the hello fixture.
async fn model(calls: &[(&str, Value)]) -> ScriptedServer {
    let scripts = calls
        .iter()
        .flat_map(|(tool, input)| [script(&tool_call_sse(tool, input)), script(HELLO)])
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

/// The test config with a [`RecordingDevice`], returned too.
fn config(dir: &Path, model: &ScriptedServer) -> (AgentConfig, Arc<RecordingDevice>) {
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir, &model.origin());
    cfg.device = Some(device.clone());
    (cfg, device)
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

fn calls(device: &RecordingDevice) -> Vec<(String, Value)> {
    device.calls.lock().unwrap().clone()
}

async fn tool_results(agent: &Agent) -> Vec<String> {
    let out = agent
        .debug_call("agent", "debugToolResults", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

#[tokio::test]
async fn notify_runs_without_card() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let out = device_call(
        &agent,
        json!({"op": "notify.post", "args": {"title": "t", "text": "x"}}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"shown": "activity"}));
    assert_eq!(
        calls(&device),
        vec![(
            "notify.post".to_string(),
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
            "notify.post".to_string(),
            json!({"title": "Done", "text": "All\nset", "conversationId": "2"})
        )]
    );
    let results = tool_results(&agent).await;
    assert_eq!(results.last().unwrap(), "Notification posted.");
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
        card_fields(&pending[0].request),
        vec![
            ("op", "share".to_string()),
            ("path", "/files/a.txt".to_string())
        ]
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let recorded = calls(&device);
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    let (op, args) = &recorded[0];
    assert_eq!(op, "share");
    let real = args["realPath"].as_str().unwrap();
    assert!(real.ends_with("vfs/files/a.txt"), "{real}");
    assert_eq!(args["mime"], "text/plain");
    assert_eq!(args["name"], "a.txt");
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "Opened the share sheet for /files/a.txt."
    );
    // The lease ended with the call.
    let again = device_call(
        &agent,
        json!({"op": "share", "args": {"path": "/files/a.txt"}}),
    )
    .await
    .unwrap_err();
    assert!(again.starts_with("CapabilityRequired"), "{again}");
    within("close", agent.close()).await.unwrap();
}

/// F4: the title is card-safe; long text is cut on the card.
#[tokio::test]
async fn share_text_card_safe() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let agent = start(cfg).await;
    let bidi = json!({"text": "hi", "title": "a\u{202E}b"});
    let err = device_call(&agent, json!({"op": "share", "args": bidi}))
        .await
        .unwrap_err();
    assert!(err.starts_with("invalid"), "{err}");
    let verdict = gate(
        &agent,
        "t1",
        json!([{"kind": "device", "op": "share", "args": bidi}]),
    )
    .await;
    assert_eq!(verdict["verdict"], "invalid", "{verdict}");
    // A line break in the title is shown as a space.
    let text = "x".repeat(2000);
    let asked = gate(
        &agent,
        "t2",
        json!([{"kind": "device", "op": "share", "args": {"text": text, "title": "a\nb"}}]),
    )
    .await;
    assert_eq!(asked["verdict"], "ask", "{asked}");
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        card_fields(&pending[0].request),
        vec![
            ("op", "share".to_string()),
            ("title", "a b".to_string()),
            ("text", format!("{}… (2000 characters)", "x".repeat(500))),
        ]
    );
    // Over 100 KB of text is refused.
    let big = "y".repeat(100 * 1024 + 1);
    let err = device_call(&agent, json!({"op": "share", "args": {"text": big}}))
        .await
        .unwrap_err();
    assert!(err.starts_with("invalid"), "{}", &err[..80.min(err.len())]);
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
        let err = device_call(
            &agent,
            json!({"op": "notify.post", "args": {"title": title, "text": "x"}}),
        )
        .await
        .unwrap_err();
        assert!(err.starts_with("invalid"), "{title}: {err}");
    }
    for args in [
        json!({"title": "t".repeat(101), "text": "x"}),
        json!({"title": "t", "text": "x".repeat(1001)}),
        json!({"title": "t", "text": "x", "conversationId": "../x"}),
        json!({"title": "t", "text": "x", "extra": 1}),
        json!({"title": "", "text": "x"}),
    ] {
        let err = device_call(&agent, json!({"op": "notify.post", "args": args}))
            .await
            .unwrap_err();
        assert!(err.starts_with("invalid"), "{err}");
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
        let err = device_call(&agent, json!({"op": "share", "args": {"path": path}}))
            .await
            .unwrap_err();
        assert!(err.starts_with("invalid"), "{path}: {err}");
    }
    assert!(calls(&device).is_empty());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn notify_rate_capped() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (mut cfg, device) = config(dir.path(), &model);
    let clock = Arc::new(ManualClock::new(NOON));
    cfg.clock = clock.clone();
    let agent = start(cfg).await;
    let post = json!({"op": "notify.post", "args": {"title": "t", "text": "x"}});
    for _ in 0..20 {
        device_call(&agent, post.clone()).await.unwrap();
        clock.advance_ms(60_000);
    }
    let err = device_call(&agent, post.clone()).await.unwrap_err();
    assert!(err.starts_with("LimitExceeded"), "{err}");
    assert_eq!(calls(&device).len(), 20);
    // The window rolls: an hour after the first post, one more fits.
    clock.set_ms(NOON + HOUR_MS);
    device_call(&agent, post.clone()).await.unwrap();
    let err = device_call(&agent, post).await.unwrap_err();
    assert!(err.starts_with("LimitExceeded"), "{err}");
    assert_eq!(calls(&device).len(), 21);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn no_provider_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    let err = device_call(
        &agent,
        json!({"op": "notify.post", "args": {"title": "t", "text": "x"}}),
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("Unsupported: no device provider"), "{err}");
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
    let req = json!([{"kind": "device", "op": "share", "args": {"text": "hi"}}]);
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
    let shared = json!({"call": allowed["lease"], "op": "share", "args": {"text": "hi"}});
    device_call(&agent, shared.clone()).await.unwrap();
    end_task(&agent, "t1").await;
    let err = device_call(&agent, shared).await.unwrap_err();
    assert!(err.starts_with("CapabilityRequired"), "{err}");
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
    let shared = json!({"call": live["lease"], "op": "share", "args": {"text": "hi"}});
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
        card_fields(&card.request),
        vec![("op", "share".to_string()), ("text", "hi".to_string())]
    );
    let recorded = calls(&device);
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].0, "share");
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}
