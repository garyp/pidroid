//! Opening links (plan 1d Task 15, G2): a surface's `openUrl` reaches `App::open_link`, and the
//! device built-in's `open_url` tool declares `device:intents.open {url}`. Every scheme asks on
//! the one approval path; `Once` is a lease, a lasting answer covers an `http(s)` link's origin
//! (`Target::Origin`) or another scheme's exact URI. A surface link's approval is answered by
//! the app, never delivered to the runtime. The provider is a [`RecordingDevice`].

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{gate, test_config};
use pidroid_core::agent::{Agent, AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::card_fields;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, PendingApproval};
use pidroid_core::device::RecordingDevice;
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::UiOpenLink;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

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

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

fn config(dir: &Path, model: &ScriptedServer) -> (AgentConfig, Arc<RecordingDevice>) {
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir, &model.origin());
    cfg.device = Some(device.clone());
    (cfg, device)
}

async fn running(cfg: AgentConfig) -> Arc<App> {
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

async fn pending(app: &App) -> Vec<PendingApproval> {
    app.with_agent(async |a: &Agent| a.approvals().pending().unwrap())
        .await
        .unwrap()
}

/// The URLs the device was asked to open, in order.
fn opened(device: &RecordingDevice) -> Vec<String> {
    device
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(op, args)| {
            assert_eq!(op, "intents.open");
            args["url"].as_str().unwrap().to_string()
        })
        .collect()
}

fn names(p: &PendingApproval) -> Vec<&'static str> {
    card_fields(&p.request)
        .into_iter()
        .map(|(n, _)| n)
        .collect()
}

/// `open_link(url)` asks: the approval's id.
async fn ask(app: &App, url: &str) -> String {
    let out = app.open_link(url).await.unwrap();
    assert_eq!(out.status, "ask", "{url}: {out:?}");
    out.approval_id.unwrap()
}

async fn stop(app: Arc<App>) {
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn ask_then_once_opens_without_lasting_grant() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let id = ask(&app, "https://a.example/x?y=1").await;
    let p = pending(&app).await;
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].id.0, id);
    assert!(p[0].task_id.starts_with("ui-open:"), "{}", p[0].task_id);
    assert_eq!(p[0].task_id.len(), "ui-open:".len() + 16);
    assert_eq!(p[0].tool, "openUrl");
    assert_eq!(
        card_fields(&p[0].request),
        vec![
            ("op", "intents.open".to_string()),
            ("scheme", "https".to_string()),
            ("origin", "https://a.example".to_string()),
            ("url", "https://a.example/x?y=1".to_string()),
        ]
    );
    assert!(
        opened(&device).is_empty(),
        "nothing opens before the answer"
    );
    app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    assert_eq!(opened(&device), vec!["https://a.example/x?y=1"]);
    assert!(pending(&app).await.is_empty());
    // The lease ended with the open: the same link asks again.
    ask(&app, "https://a.example/x?y=1").await;
    assert_eq!(opened(&device).len(), 1);
    stop(app).await;
}

#[tokio::test]
async fn always_is_per_origin() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let id = ask(&app, "https://a.example/x").await;
    app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    let out = app.open_link("https://a.example/y").await.unwrap();
    assert_eq!(
        out,
        UiOpenLink {
            status: "opened".into(),
            approval_id: None
        }
    );
    assert_eq!(
        opened(&device),
        vec!["https://a.example/x", "https://a.example/y"]
    );
    ask(&app, "https://b.example/").await;
    // http on the same host is another origin.
    ask(&app, "http://a.example/y").await;
    let grants = app.grants().await.unwrap();
    assert!(
        grants
            .iter()
            .any(|g| g.capability == "device:intents.open"
                && g.target == "links on https://a.example"),
        "{grants:?}"
    );
    stop(app).await;
}

/// The approval notification's Allow (`Native.answerApproval`, the JNI entry) reaches the same
/// `App::answer_approval`, and opens the link too.
#[tokio::test]
async fn notification_answer_opens() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let id = ask(&app, "https://a.example/n").await;
    app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::OneHour))
        .await
        .unwrap();
    assert_eq!(opened(&device), vec!["https://a.example/n"]);
    // A deny opens nothing.
    let id = ask(&app, "https://b.example/n").await;
    app.answer_approval(&id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    assert_eq!(opened(&device).len(), 1);
    stop(app).await;
}

#[tokio::test]
async fn one_outstanding_ask() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let first = ask(&app, "https://a.example/1").await;
    let second = ask(&app, "https://a.example/2").await;
    let p = pending(&app).await;
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].id.0, second);
    let err = app
        .answer_approval(&first, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Broker(_)), "{err:?}");
    assert!(opened(&device).is_empty());
    stop(app).await;
}

#[tokio::test]
async fn not_delivered_to_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, _device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let id = ask(&app, "https://a.example/d").await;
    app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let undelivered = app
        .with_agent(async |a: &Agent| a.debug_undelivered().unwrap())
        .await
        .unwrap();
    assert!(undelivered.is_empty(), "{undelivered:?}");
    // The runtime has no parked call for it, and its feed shows nothing.
    let busy = app
        .with_agent(async |a: &Agent| {
            a.debug_call("agent", "debugToolResults", "[]")
                .await
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(busy, "[]");
    stop(app).await;
}

/// G2: every scheme asks, and the card shows the scheme and the exact URI (no origin).
#[tokio::test]
async fn all_schemes_ask() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let urls = ["mailto:a@b", "tel:1", "geo:0,0", "intent://x#Intent;end"];
    for url in urls {
        let id = ask(&app, url).await;
        let p = pending(&app).await;
        assert_eq!(p.len(), 1);
        assert_eq!(names(&p[0]), vec!["op", "scheme", "url"], "{url}");
        assert_eq!(card_fields(&p[0].request)[2].1, url);
        app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
    }
    assert_eq!(opened(&device), urls);
    stop(app).await;
}

#[tokio::test]
async fn non_http_always_is_exact() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let id = ask(&app, "mailto:a@b").await;
    app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    assert_eq!(app.open_link("mailto:a@b").await.unwrap().status, "opened");
    ask(&app, "mailto:c@d").await;
    assert_eq!(opened(&device), vec!["mailto:a@b", "mailto:a@b"]);
    stop(app).await;
}

#[tokio::test]
async fn malformed_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let long = format!(
        "https://a.example/{}",
        "x".repeat(8 * 1024 - "https://a.example/".len() + 1)
    );
    assert_eq!(long.len(), 8 * 1024 + 1);
    for url in ["x/y", long.as_str(), "https://a.example/\u{202E}gpj.exe"] {
        let err = app.open_link(url).await.unwrap_err();
        assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    }
    assert!(pending(&app).await.is_empty());
    assert!(opened(&device).is_empty());
    stop(app).await;
}

/// The tool path: `open_url` parks on the card like any tool, and `Allow once` opens the link.
#[tokio::test]
async fn tool_open_url_card() {
    let dir = tempfile::tempdir().unwrap();
    let call = tool_call_sse("open_url", &json!({"url": "https://a.example/t"}));
    let model =
        ScriptedServer::start(vec![("/v1/messages", vec![script(&call), script(HELLO)])]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let outcome = within("submit", app.submit_text("open it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let p = pending(&app).await;
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].tool, "open_url");
    assert_eq!(p[0].request.capability().to_string(), "device:intents.open");
    assert_eq!(names(&p[0]), vec!["op", "scheme", "origin", "url"]);
    app.answer_approval(&p[0].id.0, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    app.with_agent(async |a: &Agent| within("resume", a.resume()).await.unwrap())
        .await
        .unwrap();
    assert_eq!(opened(&device), vec!["https://a.example/t"]);
    let results = app
        .with_agent(async |a: &Agent| {
            a.debug_call("agent", "debugToolResults", "[]")
                .await
                .unwrap()
        })
        .await
        .unwrap();
    let results: Vec<String> = serde_json::from_str(&results).unwrap();
    assert_eq!(results.last().unwrap(), "Opened https://a.example/t.");
    stop(app).await;
}

/// `CapabilityRequired` notices for `capability`, and whether the Inbox offers a grant for any.
async fn notices_for(app: &App, capability: &str) -> (usize, bool) {
    let notices = app
        .with_agent(async |a: &Agent| a.notices().unwrap())
        .await
        .unwrap();
    let n = notices
        .iter()
        .filter(|n| {
            n.kind == NoticeKind::CapabilityRequired && n.detail["capability"] == capability
        })
        .count();
    let offered = app
        .watch_inbox()
        .borrow()
        .notices
        .iter()
        .any(|n| n.capability.as_deref() == Some(capability));
    (n, offered)
}

/// C1: a link or a share is approved one at a time on its card, never from a notice (whose
/// grant would cover every use): no notice is added for a refusal, a stored one grants
/// nothing, and the Inbox offers no grant for it.
#[tokio::test]
async fn card_only_never_granted_from_notice() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    // Notices as an older core might have stored them: neither grants anything.
    let store = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let mut ids = Vec::new();
    for capability in ["device:intents.open", "device:share"] {
        let args = match capability {
            "device:share" => json!({"text": "t"}),
            _ => json!({"url": "https://a.example/"}),
        };
        let request = json!({
            "capability": capability,
            "params": {"kind": "device", "args": args},
        });
        let id = store
            .add_capability_notice(
                capability,
                "2026-11-28",
                50,
                json!({ "capability": capability, "request": request }),
            )
            .unwrap()
            .unwrap();
        ids.push(id);
    }
    drop(store);
    for id in ids {
        let res = app.grant_from_notice(id, GrantScope::Always).await;
        assert!(
            matches!(&res, Err(AppError::Invalid(m)) if m.contains("one at a time on its card")),
            "{res:?}"
        );
    }
    assert!(app
        .grants()
        .await
        .unwrap()
        .iter()
        .all(|g| !g.capability.starts_with("device:")));
    let id = ask(&app, "https://a.example/").await;
    app.answer_approval(&id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    // At the pending cap, the link is refused with no notice to grant.
    for i in 0..100 {
        let req = json!([{"kind": "device", "op": "share", "args": {"text": format!("t{i}")}}]);
        let verdict = app
            .with_agent(async |a: &Agent| gate(a, &format!("t{i}"), req).await)
            .await
            .unwrap();
        assert_eq!(verdict["verdict"], "ask", "{i}: {verdict}");
    }
    // Over the cap, a share's gate is refused, with no notice.
    let req = json!([{"kind": "device", "op": "share", "args": {"text": "over"}}]);
    let over = app
        .with_agent(async |a: &Agent| gate(a, "t100", req).await)
        .await
        .unwrap();
    assert_eq!(over["verdict"], "required", "{over}");
    let err = app.open_link("https://b.example/").await.unwrap_err();
    assert!(matches!(err, AppError::LimitExceeded(_)), "{err:?}");
    // A share outside a tool call (no lease) is refused with no notice either.
    let share = app
        .with_agent(async |a: &Agent| {
            a.debug_host_call(
                "device_call",
                Message::json(
                    json!({"ext": "device", "op": "share", "args": {"text": "x"}}).to_string(),
                ),
            )
            .await
        })
        .await
        .unwrap();
    assert!(share.unwrap_err().starts_with("CapabilityRequired"));
    for capability in ["device:intents.open", "device:share"] {
        assert_eq!(
            notices_for(&app, capability).await,
            (1, false),
            "{capability}"
        );
    }
    assert!(opened(&device).is_empty());
    stop(app).await;
}
