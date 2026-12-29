//! Opening links (plan 1d Task 15, G2): a surface's `openUrl` reaches `App::open_link`, and the
//! device built-in's `open_url` tool declares `call /device/open {op: "open", url}`. Every scheme asks on
//! the one approval path; `Once` is a lease, a lasting answer covers an `http(s)` link's origin
//! (`Target::Origin`) or another scheme's exact URI. A surface link's approval is answered by
//! the app, never delivered to the runtime. The provider is a [`RecordingDevice`].

use crate::common;

use common::{script, tool_call_sse, within, Answers};

use std::path::Path;
use std::sync::Arc;

use common::{gate, test_config};
use pidroid_core::agent::{Agent, AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, PendingApproval};
use pidroid_core::device::RecordingDevice;
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::UiOpenLink;
use pidroid_core::waker::RecordingPlatform;
use serde_json::json;
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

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
        .map(|(source, op, args)| {
            assert_eq!((source.as_str(), op.as_str()), ("/device/open", "open"));
            assert_eq!(args.as_object().unwrap().len(), 1, "{args}");
            args["url"].as_str().unwrap().to_string()
        })
        .collect()
}

fn names(p: &PendingApproval) -> Vec<String> {
    card_details(&p.request, None)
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
        card_details(&p[0].request, None),
        vec![("url".to_string(), "https://a.example/x?y=1".to_string())]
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

/// A surface link answered Deny (moved from the emulator journey `surface_link`'s Deny half,
/// journey audit 2026-12-07 #35): nothing opens, the card is gone and no grant is left, so the
/// same link asks again.
#[tokio::test]
async fn deny_opens_nothing_and_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    let id = ask(&app, "tel:5550100").await;
    app.answer_approval(&id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    assert!(
        opened(&device).is_empty(),
        "Deny opened {:?}",
        opened(&device)
    );
    assert!(pending(&app).await.is_empty());
    let again = ask(&app, "tel:5550100").await;
    assert_ne!(again, id);
    assert!(opened(&device).is_empty());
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
        grants.iter().any(|g| g.verb == "call"
            && g.path == "/device/open/https/example.a/"
            && g.matching == "prefix"),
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
    app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Always))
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
        assert_eq!(names(&p[0]), vec!["url"], "{url}");
        assert_eq!(card_details(&p[0].request, None)[0].1, url);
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
    assert_eq!(p[0].request.path().as_str(), "/device/open");
    assert_eq!(names(&p[0]), vec!["url"]);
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
    assert_eq!(results.last().unwrap(), "{\n \"shown\": \"activity\"\n}");
    stop(app).await;
}

/// `CapabilityRequired` notices for requests on device source `path`, and whether the Inbox
/// offers a grant for any.
async fn notices_for(app: &App, path: &str) -> (usize, bool) {
    let notices = app
        .with_agent(async |a: &Agent| a.notices().unwrap())
        .await
        .unwrap();
    let n = notices
        .iter()
        .filter(|n| n.kind == NoticeKind::CapabilityRequired && n.detail["request"]["path"] == path)
        .count();
    let offered = app
        .watch_inbox()
        .borrow()
        .notices
        .iter()
        .any(|n| n.request.as_deref() == Some(&format!("call {path}")));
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
    for path in ["/device/open", "/device/share"] {
        let args = match path {
            "/device/share" => json!({"op": "share", "text": "t"}),
            _ => json!({"op": "open", "url": "https://a.example/"}),
        };
        // The stored form: `args` is the arguments' text, keys sorted.
        let request = json!({"verb": "call", "path": path, "args": args.to_string()});
        let id = store
            .add_capability_notice(
                &format!("call {path}"),
                "2026-11-28",
                50,
                json!({ "request": request }),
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
        .all(|g| !g.path.starts_with("/device/")));
    let id = ask(&app, "https://a.example/").await;
    app.answer_approval(&id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    // At the pending cap, the link is refused with no notice to grant.
    for i in 0..100 {
        let req = json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "text": format!("t{i}")}}]);
        let verdict = app
            .with_agent(async |a: &Agent| gate(a, &format!("t{i}"), req).await)
            .await
            .unwrap();
        assert_eq!(verdict["verdict"], "ask", "{i}: {verdict}");
    }
    // Over the cap, a share's gate is refused, with no notice.
    let req =
        json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "text": "over"}}]);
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
                    json!({"ext": "device", "path": "/device/share", "args": {"op": "share", "text": "x"}})
                        .to_string(),
                ),
            )
            .await
        })
        .await
        .unwrap();
    assert_eq!(
        share.unwrap_err(),
        r#"DeviceError {"code":"capability_required","verb":"call","path":"/device/share"}"#
    );
    for path in ["/device/open", "/device/share"] {
        assert_eq!(notices_for(&app, path).await, (1, false), "{path}");
    }
    assert!(opened(&device).is_empty());
    stop(app).await;
}

/// A tapped or surface link need not be written in its normal form: an `http(s)` URL is
/// normalised, and the card shows and the device opens that form.
#[tokio::test]
async fn http_links_open_in_their_normal_form() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device) = config(dir.path(), &model);
    let app = running(cfg).await;
    for (written, normal) in [
        ("https://a.example", "https://a.example/"),
        ("HTTPS://A.example:443/x", "https://a.example/x"),
        ("https://a.example?x=1", "https://a.example/?x=1"),
        ("https://bücher.example/", "https://xn--bcher-kva.example/"),
    ] {
        let id = ask(&app, written).await;
        let p = pending(&app).await;
        assert_eq!(
            card_details(&p[0].request, None),
            vec![("url".to_string(), normal.to_string())]
        );
        app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
        assert_eq!(opened(&device).last().unwrap(), normal);
    }
    // What the card could not show faithfully is refused as written, not normalised away.
    for refused in [
        "https://a.example/\u{202E}x",
        " https://a.example/",
        "https://a.example/\nx",
        "https://user@a.example",
    ] {
        assert!(app.open_link(refused).await.is_err(), "{refused:?}");
    }
    stop(app).await;
}
