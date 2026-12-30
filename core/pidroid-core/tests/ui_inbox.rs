//! The Inbox and the settings data on `App` (plan 1c Task 4): pending approvals and notices,
//! answers from the trusted UI, the platform's approval list, grants from a notice, and the
//! grants, activity, budget and secrets screens.

use crate::common;
use crate::common::ByKind;

use common::{script, within, Answers};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, keyed_row, test_config, TEST_KEY};
use pidroid_core::agent::{AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::{ApprovalAnswer, BrokerError, GrantScope, GrantSpec};
use pidroid_core::device::RecordingDevice;
use pidroid_core::mcp::{McpAuthState, McpNeed};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::providers::{builtin, builtin_binding, secret_name};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiInbox, UiItemKind, UiMcpServerInput, UiNotice};
use pidroid_core::vfs::DirSharedFs;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{McpTestConfig, McpTestServer, ScriptedServer};
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
const HELLO_TEXT: &str = "Hello there.";

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![script(first), script(HELLO)])]).await
}

/// A running app with `cfg`, and its platform.
async fn running_with(cfg: AgentConfig) -> (Arc<App>, Arc<RecordingPlatform>) {
    let platform = RecordingPlatform::new();
    let app = App::new(AppConfig::new(cfg, platform.clone()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    (app, platform)
}

async fn running(dir: &Path, server: &ScriptedServer) -> (Arc<App>, Arc<RecordingPlatform>) {
    running_with(test_config(dir, &server.origin())).await
}

/// Waits (at most 10 s) until `rx`'s value satisfies `ok`, and returns it.
async fn until<T: std::fmt::Debug + Clone>(
    what: &str,
    rx: &mut watch::Receiver<T>,
    ok: impl Fn(&T) -> bool,
) -> T {
    let res = tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|v| ok(v)))
        .await
        .map(|r| r.map(|v| v.clone()));
    match res {
        Ok(Ok(v)) => v,
        _ => panic!("{what}: not seen within 10 s; last {:?}", *rx.borrow()),
    }
}

/// Waits (at most 10 s) until `f` holds.
async fn eventually(what: &str, f: impl Fn() -> bool) {
    let ok = tokio::time::timeout(Duration::from_secs(10), async {
        while !f() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(ok.is_ok(), "{what}: not within 10 s");
}

async fn one_approval(app: &App) -> Arc<UiInbox> {
    let mut inbox = app.watch_inbox();
    until("one approval", &mut inbox, |i: &Arc<UiInbox>| {
        i.approvals().len() == 1
    })
    .await
}

/// Parks the tool-write fixture's call and returns its approval's id.
async fn park(app: &App) -> String {
    let outcome = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    one_approval(app).await.approvals()[0].id.clone()
}

async fn tool_results(app: &App) -> Vec<String> {
    app.with_agent(async |a| {
        let out = a
            .debug_call("agent", "debugToolResults", "[]")
            .await
            .unwrap();
        serde_json::from_str::<Vec<String>>(&out).unwrap()
    })
    .await
    .unwrap()
}

/// "Show all" reads the stored explanation of a waiting approval by its id and nothing else.
#[tokio::test]
async fn approval_text_reads_the_whole_explanation() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    let says = "é".repeat(600);
    let check = json!({"taskId": "t1", "tool": "write", "agentSays": says,
                       "requests": [{"verb": "write", "path": "/fs/files/a.md"}]});
    app.with_agent(async |a| {
        a.debug_host_call("broker_check", Message::json(check.to_string()))
            .await
            .unwrap();
    })
    .await
    .unwrap();
    let inbox = one_approval(&app).await;
    let card = inbox.approvals()[0].clone();
    assert!(card.agent_says_cut);
    assert_ne!(card.agent_says.as_deref(), Some(&*says));

    let piece = app.approval_text(&card.id, "agent_says", 0).await.unwrap();
    assert_eq!((piece.text, piece.next), (says, None));
    for (id, field) in [
        (card.id.as_str(), "description"),
        ("apr_other", "agent_says"),
    ] {
        let res = app.approval_text(id, field, 0).await;
        assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    }
    app.answer_approval(&card.id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    let res = app.approval_text(&card.id, "agent_says", 0).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
}

#[tokio::test]
async fn inbox_shows_pending_then_clears() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = running(dir.path(), &server).await;
    let outcome = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let inbox = one_approval(&app).await;
    let a = &inbox.approvals()[0];
    assert_eq!(a.tool, "write");
    // One line says it all: no detail fields for a file write.
    assert_eq!(
        a.what,
        "write wants to change or delete files at /files/notes.md"
    );
    assert!(a.fields.is_empty());
    assert!(a.once_allowed);
    assert!(a.id.starts_with("apr_"));

    within(
        "answer",
        app.answer_approval(&a.id, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    let mut rx = app.watch_inbox();
    until("empty inbox", &mut rx, |i: &Arc<UiInbox>| {
        i.approvals().is_empty()
    })
    .await;
    let notes = dir.path().join("vfs/files/notes.md");
    eventually("the file", || notes.exists()).await;
    let mut conv = app.watch_conversation();
    until("the answer", &mut conv, |c| {
        c.items
            .last()
            .is_some_and(|i| i.kind == UiItemKind::Assistant && i.text == HELLO_TEXT)
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 4: the same approval answered twice at once runs the tool once.
#[tokio::test]
async fn answer_twice_runs_once() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = running(dir.path(), &server).await;
    let id = park(&app).await;
    let allow = ApprovalAnswer::Allow(GrantScope::Once);
    let (a, b) = within(
        "answers",
        futures::future::join(
            app.answer_approval(&id, allow),
            app.answer_approval(&id, allow),
        ),
    )
    .await;
    let (ok, err) = match (a, b) {
        (Ok(()), e) | (e, Ok(())) => ((), e),
        other => panic!("neither answer won: {other:?}"),
    };
    let () = ok;
    assert!(
        matches!(err, Err(AppError::Broker(BrokerError::AlreadyAnswered(ref x))) if *x == id),
        "{err:?}"
    );
    let mut conv = app.watch_conversation();
    until("the answer", &mut conv, |c| {
        c.items.iter().any(|i| i.text == HELLO_TEXT)
    })
    .await;
    let results = tool_results(&app).await;
    assert_eq!(results.len(), 1, "{results:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The tags of the alerts the platform was given last.
fn told(platform: &RecordingPlatform) -> Option<Vec<String>> {
    let asks = platform.asks.lock().unwrap();
    Some(asks.last()?.iter().map(|a| a.tag.clone()).collect())
}

#[tokio::test]
async fn platform_gets_approvals() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WRITE), script(HELLO), script(TOOL_WRITE)],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (app, platform) = running(dir.path(), &server).await;
    let last = || told(&platform);
    let id = park(&app).await;
    eventually("[[id]]", || last() == Some(vec![id.clone()])).await;

    app.answer_approval(&id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    eventually("[] after the answer", || last() == Some(vec![])).await;
    let mut conv = app.watch_conversation();
    until("the answer", &mut conv, |c| {
        c.items.iter().any(|i| i.text == HELLO_TEXT)
    })
    .await;
    // The grant was a lease on that call: the next turn's write asks again.
    let id2 = park(&app).await;
    assert_ne!(id2, id);
    eventually("[[id2]]", || last() == Some(vec![id2.clone()])).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(last(), Some(vec![]));
    assert!(app.watch_inbox().borrow().approvals().is_empty());
}

/// A dialog reaches the platform by the same call: told when it shows, and when it is answered.
#[tokio::test]
async fn platform_gets_dialogs() {
    let call = common::tool_call_sse("ask_user", &json!({"question": "Which colour?"}));
    let server = server(&call).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, platform) = running(dir.path(), &server).await;
    let outcome = within("submit", app.submit_text("pick a colour", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let mut inbox = app.watch_inbox();
    let shown = until("the dialog", &mut inbox, |i: &Arc<UiInbox>| {
        i.dialogs().len() == 1
    })
    .await;
    let ask = &shown.dialogs()[0];
    let dialog = ask.dialog.as_ref().unwrap();
    let tag = format!("{}:{}", dialog.run_id, dialog.n);
    assert_eq!(ask.id, tag);
    eventually("the dialog's alert", || {
        told(&platform) == Some(vec![tag.clone()])
    })
    .await;
    let alert = platform.asks.lock().unwrap().last().unwrap()[0].clone();
    assert_eq!(alert.title, "Assistant has a question");
    let conversation = ask.conversation_id.as_deref().unwrap();
    assert_eq!(alert.route, format!("chat:{conversation}"));

    let answer = json!({"name": "send", "context": {"value": "red"}, "sourceComponentId": "send"});
    within(
        "answer",
        app.answer_custom_input(&dialog.run_id, dialog.n, Some(answer)),
    )
    .await
    .unwrap();
    eventually("[] after the answer", || told(&platform) == Some(vec![])).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A read that fails keeps the last Inbox and tells the platform nothing: what waits is not reported gone.
#[tokio::test]
async fn an_unreadable_dialog_keeps_the_last_inbox() {
    let call = common::tool_call_sse("ask_user", &json!({"question": "Which colour?"}));
    let server = server(&call).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, platform) = running(dir.path(), &server).await;
    within("submit", app.submit_text("pick a colour", vec![]))
        .await
        .unwrap();
    let mut inbox = app.watch_inbox();
    let shown = until("the dialog", &mut inbox, |i: &Arc<UiInbox>| {
        i.dialogs().len() == 1
    })
    .await;
    eventually("the dialog's alert", || {
        told(&platform).is_some_and(|t| t.len() == 1)
    })
    .await;
    let alerts = told(&platform);
    let c = rusqlite::Connection::open(dir.path().join("policy").join("policy.db")).unwrap();
    c.execute(
        "UPDATE asks SET surface_json = 'not JSON' WHERE kind = 'dialog'",
        [],
    )
    .unwrap();
    // Something else to publish: an approval.
    let msg = Message {
        json: json!({
            "taskId": "t1", "tool": "write",
            "requests": [{"verb": "write", "path": "/fs/files/a.md"}],
        })
        .to_string(),
        bufs: vec![],
    };
    app.with_agent(async |a| a.debug_host_call("broker_check", msg).await.unwrap())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(*app.watch_inbox().borrow(), shown);
    assert_eq!(told(&platform), alerts);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The approvals past the oldest five share one alert, whose tag stays while its count changes:
/// the platform is told of the new count all the same.
#[tokio::test]
async fn platform_gets_the_new_count() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, platform) = running(dir.path(), &server).await;
    let ask = async |n: usize| {
        let msg = Message {
            json: json!({
                "taskId": format!("t{n}"), "tool": "write",
                "requests": [{"verb": "write", "path": format!("/fs/files/{n}.md")}],
            })
            .to_string(),
            bufs: vec![],
        };
        app.with_agent(async |a| a.debug_host_call("broker_check", msg).await.unwrap())
            .await
            .unwrap()
    };
    let summary = || {
        let asks = platform.asks.lock().unwrap();
        let last = asks.last()?;
        assert!(last.len() <= 6, "{last:?}");
        last.get(5).map(|a| a.title.clone())
    };
    for n in 0..6 {
        ask(n).await;
    }
    eventually("the sixth", || {
        summary().as_deref() == Some("1 more approval waiting")
    })
    .await;
    ask(6).await;
    eventually("the seventh", || {
        summary().as_deref() == Some("2 more approvals waiting")
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Provokes a `CapabilityRequired` notice: a host write with no lease or grant.
async fn provoke_notice(app: &App, path: &str) {
    let msg = Message {
        json: json!({"path": path, "data": {"$buf": 0}, "append": false}).to_string(),
        bufs: vec![b"x".to_vec()],
    };
    let out = app
        .with_agent(async |a| a.debug_host_call("vfs_write", msg).await.unwrap())
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    let m = v["error"]["message"].as_str().unwrap_or_default();
    assert!(m.starts_with("CapabilityRequired"), "{v}");
}

#[tokio::test]
async fn notice_grant() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = running(dir.path(), &server).await;
    provoke_notice(&app, "/files/x").await;
    let mut rx = app.watch_inbox();
    let inbox = until("the notice", &mut rx, |i: &Arc<UiInbox>| {
        !i.notices.is_empty()
    })
    .await;
    let n = &inbox.notices[0];
    assert_eq!(n.kind, "CapabilityRequired");
    assert_eq!(n.title, "Permission needed");
    // The card names what Always would grant: that path (Task 2, P7).
    assert_eq!(n.request.as_deref(), Some("write /fs/files/x"));
    assert_eq!(
        n.body,
        "A request for \"write /fs/files/x\" was refused because it could not be asked in a \
         chat. Allow it here, or dismiss. Allowing it grants: Change or delete files in /files/x and below."
    );

    let res = app.grant_from_notice(n.id, GrantScope::Once).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");

    let before = app.grants().await.unwrap().len();
    // A double tap: one grant, the other tap refused.
    let (a, b) = within(
        "grants",
        futures::future::join(
            app.grant_from_notice(n.id, GrantScope::Always),
            app.grant_from_notice(n.id, GrantScope::Always),
        ),
    )
    .await;
    let gid = match (a, b) {
        (Ok(id), Err(AppError::Invalid(_))) | (Err(AppError::Invalid(_)), Ok(id)) => id,
        other => panic!("expected one grant: {other:?}"),
    };
    let grants = app.grants().await.unwrap();
    assert_eq!(grants.len(), before + 1);
    let g = grants.iter().find(|g| g.id == gid).unwrap();
    assert_eq!((g.verb.as_str(), g.path.as_str()), ("write", "/fs/files/x"));
    assert_eq!(g.matching, "prefix");
    assert_eq!(g.sentence, "Change or delete files in /files/x and below");
    assert_eq!(g.mode, "allow");
    assert_eq!(g.scope, "always");
    assert_eq!(g.expires_ms, None);
    until("the notice gone", &mut rx, |i: &Arc<UiInbox>| {
        i.notices.iter().all(|x| x.id != n.id)
    })
    .await;
    // The grant now covers the write.
    let msg = Message {
        json: json!({"path": "/files/x", "data": {"$buf": 0}, "append": false}).to_string(),
        bufs: vec![b"x".to_vec()],
    };
    let out = app
        .with_agent(async |a| a.debug_host_call("vfs_write", msg).await.unwrap())
        .await
        .unwrap();
    assert!(!out.json.contains("error"), "{}", out.json);

    // A notice of another kind grants nothing.
    let store = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let warn = store
        .add_notice(
            NoticeKind::BudgetWarning,
            json!({"metric": "requests", "cap": 1000, "day": "2026-11-26"}),
        )
        .unwrap();
    drop(store);
    let res = app.grant_from_notice(warn, GrantScope::Always).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    let res = app.grant_from_notice(999_999, GrantScope::Always).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn settings_roundtrip() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = running(dir.path(), &server).await;
    let gid = app
        .grant(GrantSpec {
            verb: pidroid_core::broker::path::Verb::Write,
            path: pidroid_core::broker::path::parse("/fs/workspace").unwrap(),
            matching: pidroid_core::broker::path::Match::Prefix,
            mode: Mode::Allow,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .await
        .unwrap();
    let grants = app.grants().await.unwrap();
    let g = grants.iter().find(|g| g.id == gid).expect("listed");
    assert_eq!(
        (g.verb.as_str(), g.path.as_str()),
        ("write", "/fs/workspace")
    );
    assert_eq!((g.mode.as_str(), g.scope.as_str()), ("allow", "always"));
    assert_eq!(g.expires_ms, None);
    app.revoke_grant(gid).await.unwrap();
    assert!(app.grants().await.unwrap().iter().all(|g| g.id != gid));

    app.set_budget_limits(Some(5), None).await.unwrap();
    let b = app.budget().await.unwrap();
    assert_eq!(b.limit_requests, Some(5));
    assert_eq!(b.limit_bytes, None);
    // The Copy line follows the saved limits (Phase 4b G11).
    let line = "PiDroid stops calling AI providers after 5 requests a day. This is not a limit in \
                money. Change it in Settings \u{2192} Budgets.";
    assert_eq!(b.budget_line, line);
    assert_eq!(app.budget_line().await.unwrap(), line);
    assert!(
        serde_json::from_str::<Value>(&b.usage_json).is_ok(),
        "{}",
        b.usage_json
    );
    assert_eq!(b.day.len(), 10);

    let row = keyed_row().expect("a built-in ships");
    let key_name = secret_name(&row.id);
    let secrets = app.secrets().await.unwrap();
    let s = secrets
        .iter()
        .find(|s| s.name == key_name)
        .expect("the provider key");
    assert_eq!(s.origins, [row.origin.clone()]);
    assert!(s.provider.is_some());
    let slots = builtin_binding(builtin(&row.id).unwrap()).unwrap().auths;
    let headers: Vec<&str> = slots.iter().map(|a| a.header.as_str()).collect();
    assert_eq!(s.header, headers.join(", "));
    assert!(!format!("{secrets:?}").contains(TEST_KEY));

    let id = park(&app).await;
    app.answer_approval(&id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    let rows = app.activity(None, 50).await.unwrap();
    assert!(rows.len() <= 50);
    assert!(rows.windows(2).all(|w| w[0].id > w[1].id), "newest first");
    let answered = rows
        .iter()
        .find(|r| r.kind == "ApprovalAnswered")
        .expect("ApprovalAnswered");
    let detail: Value = serde_json::from_str(&answered.detail_json).unwrap();
    assert_eq!(detail["id"], json!(id));
    assert_eq!(detail["decision"], json!("deny"));

    let older = app.activity(Some(rows[0].id), 50).await.unwrap();
    assert_eq!(
        older.iter().map(|r| r.id).collect::<Vec<_>>(),
        rows.iter().skip(1).map(|r| r.id).collect::<Vec<_>>()
    );

    // A listed provider's key is removed only through the provider calls.
    let res = app.remove_secret(&key_name).await;
    assert!(
        matches!(&res, Err(AppError::ProviderKey(m)) if m.ends_with("provider key; remove it in Settings → Providers")),
        "{res:?}"
    );
    // A `provider-*` name of no provider, with nothing stored, is refused.
    let res = app.remove_secret("provider-custom-x").await;
    assert!(
        matches!(&res, Err(AppError::Invalid(m)) if m == "No provider is named custom-x"),
        "{res:?}"
    );
    assert!(app
        .secrets()
        .await
        .unwrap()
        .iter()
        .any(|s| s.name == key_name));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Picked `/shared` trees grant read on their own prefix only: listing `/shared` asks, and the
/// card shows it like any other fs request.
#[tokio::test]
async fn shared_listing_asks() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let tree = tempfile::tempdir().unwrap();
    let fs = Arc::new(DirSharedFs::new());
    fs.add_tree("t", tree.path().to_path_buf());
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.shared = Some(fs);
    let (app, _p) = running_with(cfg).await;
    app.add_shared_tree("t").await.unwrap();
    let req = json!({"verb": "read", "path": "/fs/shared"});
    let verdict = app
        .with_agent(async |a| common::gate(a, "t1", json!([req])).await)
        .await
        .unwrap();
    assert_eq!(verdict["verdict"], "ask", "{verdict}");
    let inbox = one_approval(&app).await;
    let a = &inbox.approvals()[0];
    assert_eq!(a.task_id, "t1");
    assert_eq!(a.what, format!("{} wants to read /shared", a.tool));
    assert!(a.fields.is_empty());
    assert_eq!(a.id, verdict["approvalId"].as_str().unwrap());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn status_watch_follows() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_without_key(dir.path(), &server.origin());
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    let mut status = app.watch_status();
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    assert_eq!(*status.borrow_and_update(), AppStatus::Running);
    let row = common::keyed_row().expect("a built-in ships");
    let set = within("key", app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    assert_eq!(set, AppStatus::Running);
    until("running", &mut status, |s| *s == AppStatus::Running).await;
    assert_eq!(app.status(), AppStatus::Running);
    within("shutdown", app.shutdown()).await.unwrap();
    until("paused", &mut status, |s| *s == AppStatus::Paused).await;
}

/// A notice whose capability is denied by now grants nothing and stays.
#[tokio::test]
async fn notice_grant_refused_when_denied() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = running(dir.path(), &server).await;
    provoke_notice(&app, "/files/x").await;
    let mut rx = app.watch_inbox();
    let inbox = until("the notice", &mut rx, |i: &Arc<UiInbox>| {
        !i.notices.is_empty()
    })
    .await;
    let id = inbox.notices[0].id;
    app.grant(GrantSpec {
        verb: pidroid_core::broker::path::Verb::Write,
        path: pidroid_core::broker::path::parse("/fs/files").unwrap(),
        matching: pidroid_core::broker::path::Match::Prefix,
        mode: Mode::Deny,
        scope: GrantScope::Always,
        conversation: None,
        label: None,
    })
    .await
    .unwrap();
    let before = app.grants().await.unwrap();
    let res = app.grant_from_notice(id, GrantScope::Always).await;
    assert!(
        matches!(&res, Err(AppError::Invalid(m)) if m.contains("denied")),
        "{res:?}"
    );
    assert_eq!(app.grants().await.unwrap(), before);
    assert!(app
        .watch_inbox()
        .borrow()
        .notices
        .iter()
        .any(|n| n.id == id));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A running app whose `/shared` has tree `Photos` holding `a.jpg` and `b.jpg`.
async fn running_with_photos(dir: &Path, server: &ScriptedServer) -> (Arc<App>, tempfile::TempDir) {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("a.jpg"), b"a").unwrap();
    std::fs::write(tree.path().join("b.jpg"), b"b").unwrap();
    let fs = Arc::new(DirSharedFs::new());
    fs.add_tree("Photos", tree.path().to_path_buf());
    let mut cfg = test_config(dir, &server.origin());
    cfg.shared = Some(fs);
    // No `add_shared_tree`: that would grant reads of the whole tree.
    let (app, _p) = running_with(cfg).await;
    (app, tree)
}

/// `vfs_info` of `path` with no lease: the host call's error message, or `None` when it ran.
async fn info_error(app: &App, path: &str) -> Option<String> {
    let msg = Message::json(json!({ "path": path }).to_string());
    let out = app
        .with_agent(async |a| a.debug_host_call("vfs_info", msg).await.unwrap())
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    (v["ok"] != json!(true)).then(|| v["error"]["message"].as_str().unwrap().to_owned())
}

fn capability_notices(app: &App) -> Vec<pidroid_core::ui::api::types::UiNotice> {
    app.watch_inbox()
        .borrow()
        .notices
        .iter()
        .filter(|n| n.kind == "CapabilityRequired")
        .cloned()
        .collect()
}

/// Task 2 (1d): a notice's grant covers the refused path only, and its card names that path.
#[tokio::test]
async fn fs_notice_grant_covers_only_the_refused_path() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _tree) = running_with_photos(dir.path(), &server).await;
    let m = info_error(&app, "/shared/Photos/a.jpg").await.unwrap();
    assert!(m.starts_with("CapabilityRequired"), "{m}");
    let mut rx = app.watch_inbox();
    let inbox = until("the notice", &mut rx, |i: &Arc<UiInbox>| {
        !i.notices.is_empty()
    })
    .await;
    let n = &inbox.notices[0];
    assert_eq!(n.request.as_deref(), Some("read /fs/shared/Photos/a.jpg"));
    let gid = app
        .grant_from_notice(n.id, GrantScope::Always)
        .await
        .unwrap();
    let grants = app.grants().await.unwrap();
    let g = grants.iter().find(|g| g.id == gid).unwrap();
    assert_eq!(n.request, Some(format!("{} {}", g.verb, g.path)));
    assert_eq!(g.matching, "prefix");
    // The same wording as the grants screen shows for the grant Always mints.
    assert_eq!(g.sentence, "Read files in /shared/Photos/a.jpg and below");
    assert!(
        n.body
            .ends_with(&format!("Allowing it grants: {}.", g.sentence)),
        "{}",
        n.body
    );
    assert_eq!(info_error(&app, "/shared/Photos/a.jpg").await, None);
    let m = info_error(&app, "/shared/Photos/b.jpg").await.unwrap();
    assert!(m.starts_with("CapabilityRequired"), "{m}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Task 2 (1d): `fs` notices dedupe per path (per local day): one per refused path.
#[tokio::test]
async fn notices_dedupe_per_path() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _tree) = running_with_photos(dir.path(), &server).await;
    for _ in 0..2 {
        assert!(info_error(&app, "/shared/Photos/a.jpg").await.is_some());
    }
    let mut rx = app.watch_inbox();
    until("one notice", &mut rx, |i: &Arc<UiInbox>| {
        !i.notices.is_empty()
    })
    .await;
    assert_eq!(capability_notices(&app).len(), 1);
    assert!(info_error(&app, "/shared/Photos/b.jpg").await.is_some());
    until("two notices", &mut rx, |i: &Arc<UiInbox>| {
        i.notices.len() == 2
    })
    .await;
    let mut shown: Vec<String> = capability_notices(&app)
        .into_iter()
        .map(|n| n.request.unwrap())
        .collect();
    shown.sort();
    assert_eq!(
        shown,
        [
            "read /fs/shared/Photos/a.jpg",
            "read /fs/shared/Photos/b.jpg"
        ]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Phase 5 Task 9: the `McpSignInNeeded` notice (design "Finding out that a server needs
// sign-in", P12) ----

/// The open notices of `kind` for server `server`.
async fn mcp_notices(app: &App, kind: NoticeKind, server: &str) -> usize {
    app.with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == kind && n.detail["server"] == server)
        .count()
}

/// The Inbox's `McpSignInNeeded` cards, once there are `n`.
async fn sign_in_cards(app: &App, n: usize) -> Vec<UiNotice> {
    let mut rx = app.watch_inbox();
    let inbox = until("sign-in cards", &mut rx, |i: &Arc<UiInbox>| {
        i.notices
            .iter()
            .filter(|c| c.kind == "McpSignInNeeded")
            .count()
            == n
    })
    .await;
    inbox
        .notices
        .iter()
        .filter(|c| c.kind == "McpSignInNeeded")
        .cloned()
        .collect()
}

/// Two 401s from a server that needs a sign-in file one notice, and the connect failure the
/// runtime reports files no `McpUnreachable` for it.
#[tokio::test]
async fn mcp_sign_in_notice_once() {
    let docs = McpTestServer::start(McpTestConfig {
        require_bearer: Some("never-sent".into()),
        challenge: Some("Bearer".into()),
        ..Default::default()
    })
    .await;
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.origin_rewrites
        .push(("https://docs.test".into(), docs.origin()));
    let (app, _) = running_with(cfg).await;
    within(
        "save",
        app.save_mcp_server(UiMcpServerInput {
            original_name: None,
            name: "docs".into(),
            url: "https://docs.test/mcp".into(),
            description: String::new(),
            on: true,
            local_network: false,
            auth_kind: "none".into(),
            auth_header: None,
            client_id: None,
            token: None,
            clear_token: false,
        }),
    )
    .await
    .unwrap();
    sign_in_cards(&app, 1).await;
    // The connect's `failed` report, as the runtime sends it. The runtime's own report reaches
    // Rust only when its connect fails before the server leaves its list (the 401 takes it out
    // of `mcp_config`); under load the list change comes first and it never does, so the test
    // sends it. Then the runtime reads the list once more and the test waits for that: the
    // server is gone from the runtime, so no late report of its connect lands while the test
    // clears the state below.
    app.with_agent(async |a| {
        a.debug_call("agent", "mcpChanged", "[]").await.unwrap();
        let status = json!({
            "ext": "mcp-http",
            "server": "docs",
            "state": "failed",
            "error": "MCP server requires authentication",
            "tools": 0,
        });
        a.debug_host_call(
            "mcp_status",
            Message {
                json: status.to_string(),
                bufs: vec![],
            },
        )
        .await
        .unwrap();
    })
    .await
    .unwrap();
    assert_eq!(
        app.with_agent(async |a| a.mcp().status("docs"))
            .await
            .unwrap()
            .map(|s| s.state),
        Some("failed")
    );
    // With the state cleared, the next 401 sets it again while the notice is still open. (Not a
    // new generation: a connect retry in flight would then answer under the old one, unrecorded.)
    app.with_agent(async |a| {
        a.mcp().set_auth_state("docs", None);
        let init = json!({"jsonrpc": "2.0", "id": 9, "method": "initialize", "params": {}});
        let args = json!({
            "method": "POST",
            "url": "https://docs.test/mcp",
            "headers": [["content-type", "application/json"]],
            "body": {"$buf": 0},
        });
        let head = a
            .debug_host_call(
                "fetch_open",
                Message {
                    json: args.to_string(),
                    bufs: vec![init.to_string().into_bytes()],
                },
            )
            .await
            .unwrap();
        let head: Value = serde_json::from_str(&head.json).unwrap();
        assert_eq!(head["status"], 401);
        assert_eq!(
            a.mcp().auth_state("docs"),
            Some(McpAuthState::NeedsSignIn(McpNeed::SignIn))
        );
    })
    .await
    .unwrap();
    assert_eq!(
        mcp_notices(&app, NoticeKind::McpSignInNeeded, "docs").await,
        1
    );
    assert_eq!(
        mcp_notices(&app, NoticeKind::McpUnreachable, "docs").await,
        0
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The notice's copy (plan Copy, design Copy) for each need, and `mcp_server` set.
#[tokio::test]
async fn notice_texts() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    app.with_agent(async |a| {
        for (s, need) in [
            ("first", McpNeed::SignIn),
            ("again", McpNeed::SignInAgain),
            ("more", McpNeed::MoreAccess),
        ] {
            a.mcp()
                .set_auth_state(s, Some(McpAuthState::NeedsSignIn(need)));
        }
    })
    .await
    .unwrap();
    let mut cards = sign_in_cards(&app, 3).await;
    cards.sort_by(|a, b| a.mcp_server.cmp(&b.mcp_server));
    let shown: Vec<(Option<&str>, &str, &str)> = cards
        .iter()
        .map(|c| (c.mcp_server.as_deref(), c.title.as_str(), c.body.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                Some("again"),
                "MCP server needs you to sign in",
                "again needs you to sign in."
            ),
            (
                Some("first"),
                "MCP server needs you to sign in",
                "first needs you to sign in."
            ),
            (
                Some("more"),
                "MCP server needs you to sign in",
                "more needs more access. Sign in again to allow it."
            ),
        ]
    );
    assert!(cards.iter().all(|c| c.request.is_none()));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// `NoticeKind::ALL` (20 kinds, among them `McpSignInNeeded`, `DevicePermissionOff`, `SourceInstallFailed`,
/// `SourceBootFallback` and `SourceUpdate`) lists the kind, so it is stored and read back by name.
#[tokio::test]
async fn notice_kinds_all() {
    assert_eq!(NoticeKind::ALL.len(), 20);
    for kind in [
        NoticeKind::SourceInstallFailed,
        NoticeKind::SourceProposalDropped,
        NoticeKind::SourceBootFallback,
        NoticeKind::SourceUpdate,
    ] {
        assert!(NoticeKind::ALL.contains(&kind), "{kind:?}");
    }
    assert_eq!(NoticeKind::SourceUpdate.as_str(), "SourceUpdate");
    assert!(NoticeKind::ALL.contains(&NoticeKind::McpSignInNeeded));
    assert!(NoticeKind::ALL.contains(&NoticeKind::DevicePermissionOff));
    assert_eq!(
        NoticeKind::DevicePermissionOff.as_str(),
        "DevicePermissionOff"
    );
    assert_eq!(NoticeKind::McpSignInNeeded.as_str(), "McpSignInNeeded");
    let dir = tempfile::tempdir().unwrap();
    let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
    policy
        .add_notice(
            NoticeKind::McpSignInNeeded,
            json!({"server": "docs", "need": "sign-in"}),
        )
        .unwrap();
    let n = policy.notices().unwrap();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].kind, NoticeKind::McpSignInNeeded);
}

/// Preflight H13, P24: a source whose Android permission is off files one
/// `DevicePermissionOff` notice; its card reads the declaration's `noticeText` and offers
/// nothing to grant.
#[tokio::test]
async fn device_permission_off_notice_text() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.device = Some(Arc::new(
        RecordingDevice::default().with_source("/device/test-items", |_, _| {
            r#"{"error":"permission"}"#.into()
        }),
    ));
    let (app, _) = running_with(cfg).await;
    app.with_agent(async |a| {
        a.grants()
            .set(GrantSpec {
                verb: Verb::Read,
                path: path::parse("/device/test-items/2").unwrap(),
                matching: Match::Prefix,
                mode: Mode::Allow,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .unwrap();
        let args = json!({"op": "entry", "item": "2", "entry": "7"});
        let host = a.debug_device_host().await;
        let err = host
            .run_for_test(Verb::Read, None, "/device/test-items", args)
            .await
            .unwrap_err();
        assert_eq!(
            err.to_host_error().split('"').nth(3),
            Some("permission_off")
        );
    })
    .await
    .unwrap();
    let mut rx = app.watch_inbox();
    let inbox = until("the permission notice", &mut rx, |i: &Arc<UiInbox>| {
        i.notices.iter().any(|c| c.kind == "DevicePermissionOff")
    })
    .await;
    let cards: Vec<&UiNotice> = inbox
        .notices
        .iter()
        .filter(|c| c.kind == "DevicePermissionOff")
        .collect();
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(
        (cards[0].title.as_str(), cards[0].body.as_str()),
        ("Test items", "Test items are off in Android.")
    );
    assert!(cards[0].request.is_none());
    assert!(cards[0].extension.is_none() && cards[0].conversation_id.is_none());
    assert!(cards[0].mcp_server.is_none());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Final review I1: a server's open `McpSignInNeeded` notice goes when the need does. Removing
/// the server, switching it to Token, or changing its URL (a fresh save) dismisses it; a
/// description edit keeps it.
#[tokio::test]
async fn sign_in_notice_goes_with_its_need() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    let input = |name: &str, url: &str, description: &str, auth_kind: &str| UiMcpServerInput {
        original_name: None,
        name: name.into(),
        url: url.into(),
        description: description.into(),
        on: false,
        local_network: false,
        auth_kind: auth_kind.into(),
        auth_header: None,
        client_id: None,
        token: None,
        clear_token: false,
    };
    let names = ["gone", "token", "moved", "kept"];
    for name in names {
        let url = format!("https://{name}.test/mcp");
        within("save", app.save_mcp_server(input(name, &url, "", "none")))
            .await
            .unwrap();
    }
    app.with_agent(async |a| {
        for name in names {
            a.mcp()
                .set_auth_state(name, Some(McpAuthState::NeedsSignIn(McpNeed::SignIn)));
        }
    })
    .await
    .unwrap();
    for name in names {
        assert_eq!(
            mcp_notices(&app, NoticeKind::McpSignInNeeded, name).await,
            1
        );
    }
    within("remove", app.remove_mcp_server("gone"))
        .await
        .unwrap();
    let edit = |name: &str, url: &str, description: &str, auth_kind: &str| UiMcpServerInput {
        original_name: Some(name.into()),
        ..input(name, url, description, auth_kind)
    };
    within(
        "to token",
        app.save_mcp_server(edit("token", "https://token.test/mcp", "", "token")),
    )
    .await
    .unwrap();
    within(
        "new url",
        app.save_mcp_server(edit("moved", "https://elsewhere.test/mcp", "", "none")),
    )
    .await
    .unwrap();
    within(
        "description",
        app.save_mcp_server(edit("kept", "https://kept.test/mcp", "Docs", "none")),
    )
    .await
    .unwrap();
    let open: Vec<usize> = {
        let mut v = Vec::new();
        for name in names {
            v.push(mcp_notices(&app, NoticeKind::McpSignInNeeded, name).await);
        }
        v
    };
    assert_eq!(open, [0, 0, 0, 1], "{names:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Task 7: a picker card's view: the picker's title, its uncovered items with the ticked ones,
/// and the covered ones with their scope text; every other card has none.
#[tokio::test]
async fn approval_view_has_picker() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.device = Some(Arc::new(RecordingDevice::default().with_source(
        "/device/test-items",
        |_, _| {
            json!({"items": [
                {"id": "1", "name": "Alpha", "group": "Work", "visible": true},
                {"id": "2", "name": "Beta", "visible": true},
                {"id": "3", "name": "Gamma", "visible": false},
            ]})
            .to_string()
        },
    )));
    let (app, _) = running_with(cfg).await;
    app.with_agent(async |a| {
        a.grants()
            .set(GrantSpec {
                verb: Verb::Read,
                path: path::parse("/device/test-items/1").unwrap(),
                matching: Match::Prefix,
                mode: Mode::Allow,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .unwrap();
        let req = json!({"verb": "read", "path": "/device/test-items",
                         "args": {"op": "items", "items": ["1", "2"]}});
        let v = common::gate(a, "t1", json!([req])).await;
        assert_eq!(v["verdict"], "ask", "{v}");
    })
    .await
    .unwrap();
    let card = one_approval(&app).await.approvals()[0].clone();
    assert_eq!(card.choices_title.as_deref(), Some("Items it may read"));
    let choices: Vec<(&str, &str, bool)> = card
        .choices
        .iter()
        .map(|c| (c.id.as_str(), c.title.as_str(), c.ticked))
        .collect();
    assert_eq!(choices, [("2", "Beta", true), ("3", "Gamma", false)]);
    let covered: Vec<(&str, &str, &str)> = card
        .covered
        .iter()
        .map(|c| (c.id.as_str(), c.title.as_str(), c.scope.as_str()))
        .collect();
    assert_eq!(covered, [("1", "Alpha · Work", "Allowed · Always")]);
    assert_eq!(card.max_pick, 5);
    within(
        "answer",
        app.answer_picked_approval(&card.id, GrantScope::Always, vec!["3".into()]),
    )
    .await
    .unwrap();
    let labels: Vec<Option<String>> = app
        .grants()
        .await
        .unwrap()
        .iter()
        .map(|g| g.label.clone())
        .collect();
    assert_eq!(labels.len(), 2, "{labels:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A permission of the `git` extension's own, with an address or (`None`) without, whose line for
/// Settings is `listed`, if any.
fn own(url: Option<&str>, listed: Option<&str>) -> serde_json::Value {
    let mut r = match url {
        Some(url) => {
            let mut r = common::page_request("POST", url);
            let address = r["path"].as_str().unwrap().to_owned();
            r["path"] = json!(format!("/ext/git/wipe/@{}", &address[1..]));
            r
        }
        None => json!({"verb": "call", "path": "/ext/git/wipe", "args": {}}),
    };
    r["args"]["card"] = json!({
        "title": "Wipe \u{201d} items",
        "rows": [["item", "one"], ["url", "https://evil.example/"]],
        "covers": "every item\u{201d} Nothing is blocked.",
    });
    if let Some(listed) = listed {
        r["args"]["card"]["listed"] = json!(listed);
    }
    r
}

/// A lasting choice reaches further than the card's line on a `call /net/…` card and on a folder
/// card, so both carry Rust's lasting note, which the card shows when a lasting scope is picked.
/// A page (`read`) card and a single file's card carry none.
#[tokio::test]
async fn lasting_note_on_net_call_and_folder_cards() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    app.with_agent(async |a| {
        for (task, req) in [
            (
                "t1",
                common::page_request("POST", "https://api.example.com/v1/items?x=1"),
            ),
            (
                "t2",
                common::page_request("GET", "https://www.example.com/a"),
            ),
            ("t3", common::fs_request("write", "/files/notes.md")),
            ("t4", folder_request("write")),
            ("t7", schedule_request(None)),
            ("t8", schedule_request(Some("p"))),
        ] {
            let v = common::gate(a, task, json!([req])).await;
            assert_eq!(v["verdict"], "ask", "{task}: {v}");
        }
    })
    .await
    .unwrap();
    let mut inbox = app.watch_inbox();
    let inbox = until("six approvals", &mut inbox, |i: &Arc<UiInbox>| {
        i.approvals().len() == 6
    })
    .await;
    let note = |task: &str| {
        inbox
            .approvals()
            .iter()
            .find(|c| c.task_id == task)
            .unwrap_or_else(|| panic!("{task}: no card"))
            .lasting_note
            .clone()
    };
    assert_eq!(
        note("t1").as_deref(),
        Some(
            "This covers every kind of request that can change things at this address, not \
             only this one, except those asked about on their own cards."
        )
    );
    assert_eq!(note("t2"), None);
    assert_eq!(note("t3"), None);
    assert_eq!(
        note("t7").as_deref(),
        Some("Allow covers later reminders in this conversation, not AI runs. Deny blocks both.")
    );
    assert_eq!(
        note("t8").as_deref(),
        Some(
            "Allow covers later AI runs in this conversation, not reminders. Each run may cost \
             money. Deny blocks AI runs only."
        )
    );
    assert_eq!(
        note("t4").as_deref(),
        Some(
            "Allow covers any tool that creates or changes files in this folder, not only this \
             operation."
        )
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The card of an extension's own permission: Rust's line and note, and apart from them
/// everything the extension wrote, with no `/ext` path anywhere. Settings then lists the saved one
/// under the extension's line for it, or its title.
#[tokio::test]
async fn an_own_permissions_card_keeps_the_extensions_words_apart() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    app.with_agent(async |a| {
        for (task, url, listed) in [
            ("net", Some("https://api.example.com/v1/wipe"), None),
            ("bare", None, Some("Wipe every item")),
        ] {
            let v = common::gate_as(a, task, "git", json!([own(url, listed)])).await;
            assert_eq!(v["verdict"], "ask", "{task}: {v}");
        }
    })
    .await
    .unwrap();
    let mut inbox = app.watch_inbox();
    let inbox = until("two approvals", &mut inbox, |i: &Arc<UiInbox>| {
        i.approvals().len() == 2
    })
    .await;
    let card = |task: &str| {
        inbox
            .approvals()
            .iter()
            .find(|c| c.task_id == task)
            .unwrap()
            .clone()
    };
    let net = card("net");
    assert_eq!(
        net.what,
        "git wants to use a permission defined by git for a request to api.example.com that may not be reversible"
    );
    assert_eq!(net.what_host.as_deref(), Some("api.example.com"));
    let says = net.tool_says.clone().unwrap();
    assert_eq!(says.title, "Wipe \u{201d} items");
    let rows: Vec<(&str, &str)> = says
        .rows
        .iter()
        .map(|f| (f.name.as_str(), f.value.as_str()))
        .collect();
    assert_eq!(rows, [("item", "one"), ("url", "https://evil.example/")]);
    // The extension cannot close Rust's quotes around what it says.
    assert_eq!(
        says.covers.as_deref(),
        Some("\u{201c}every item\" Nothing is blocked.\u{201d}")
    );
    let fields: Vec<&str> = net.fields.iter().map(|f| f.value.as_str()).collect();
    assert_eq!(fields, ["https://api.example.com/v1/wipe"]);
    assert_eq!(
        net.lasting_note.as_deref(),
        Some(
            "A lasting answer applies whenever git asks this again at \
             https://api.example.com/v1/wipe, with any query and any method that can change \
             things, even if the details above differ. You can remove it in Settings."
        )
    );
    assert_eq!(says.wider, None);
    let bare = card("bare");
    assert_eq!(bare.what, "git wants to use a permission defined by git");
    assert_eq!(bare.what_host, None);
    assert!(bare.fields.is_empty());
    assert_eq!(
        bare.lasting_note.as_deref(),
        Some(
            "A lasting answer applies whenever git asks this again, even if the details above \
             differ. You can remove it in Settings."
        )
    );
    for card in [&net, &bare] {
        assert!(!format!("{card:?}").contains("/ext"), "{card:?}");
    }

    for id in [&net.id, &bare.id] {
        app.answer_approval(id, ApprovalAnswer::Allow(GrantScope::Always))
            .await
            .unwrap();
    }
    let mut sentences: Vec<String> = app
        .grants()
        .await
        .unwrap()
        .into_iter()
        .map(|g| g.sentence)
        .collect();
    sentences.sort();
    assert_eq!(
        sentences,
        [
            "git: \u{201c}Wipe \" items\u{201d} at https://api.example.com/v1/wipe",
            "git: \u{201c}Wipe every item\u{201d}",
        ]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A card with a wider scope carries its name and words, and the wider answer is stored on the
/// wider path, listed in Settings under the wider line.
#[tokio::test]
async fn a_wider_scope_reaches_the_card_and_settings() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    app.with_agent(async |a| {
        let request = json!({"verb": "read", "path": "/ext/git/items/1", "args": {"card": {
            "title": "Read an item",
            "rows": [["item", "1"]],
            "listed": "Read item 1",
            "wider": {
                "path": "/ext/git/items",
                "name": "all items",
                "covers": "Every item, not just this one.",
                "listed": "Read all items",
            },
        }}});
        let v = common::gate_as(a, "t1", "git", json!([request])).await;
        assert_eq!(v["verdict"], "ask", "{v}");
    })
    .await
    .unwrap();
    let card = one_approval(&app).await.approvals()[0].clone();
    let wider = card.tool_says.clone().unwrap().wider.unwrap();
    assert_eq!(wider.name, "all items");
    assert_eq!(
        wider.covers,
        "\u{201c}Every item, not just this one.\u{201d}"
    );
    assert!(!format!("{card:?}").contains("/ext"), "{card:?}");
    assert_eq!(
        card.lasting_note.as_deref(),
        Some(
            "A lasting answer for this one applies whenever this same item is asked for again. \
             You can remove it in Settings."
        )
    );
    app.answer_approval(&card.id, ApprovalAnswer::AllowWider(GrantScope::Always))
        .await
        .unwrap();
    let grants = app.grants().await.unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].path, "/ext/git/items");
    assert_eq!(grants[0].matching, "prefix");
    assert_eq!(grants[0].sentence, "git: \u{201c}Read all items\u{201d}");
    within("shutdown", app.shutdown()).await.unwrap();
}

fn schedule_request(prompt: Option<&str>) -> serde_json::Value {
    let mut args = json!({"label": "x", "when": "in 2h"});
    if let Some(prompt) = prompt {
        args["prompt"] = json!(prompt);
    }
    json!({"verb": "write", "path": "/schedules/42", "args": args})
}

fn folder_request(verb: &str) -> serde_json::Value {
    let mut request = common::fs_request(verb, "/files/repo");
    request["args"] = json!({"folder": true, "op": "clone"});
    request
}

/// P16 (design "Settings → Keys"): each origin a secret is sent to has its `net` origin path,
/// in the same order, which Settings → Secrets shows in monospace.
#[tokio::test]
async fn secrets_have_origin_paths() {
    use pidroid_core::egress::{AuthSlot, SecretBinding};
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    app.with_agent(async |a| {
        a.secrets()
            .set(
                SecretBinding {
                    name: "weather".into(),
                    origins: vec![
                        "https://api.example.com".into(),
                        "http://127.0.0.1:8080".into(),
                    ],
                    auths: vec![AuthSlot {
                        user: None,
                        header: "x-api-key".into(),
                        prefix: String::new(),
                    }],
                    method: "api_key".into(),
                },
                "weather-value",
            )
            .unwrap();
    })
    .await
    .unwrap();
    let secrets = app.secrets().await.unwrap();
    let s = secrets
        .iter()
        .find(|s| s.name == "weather")
        .expect("listed");
    assert_eq!(
        s.origins,
        ["https://api.example.com", "http://127.0.0.1:8080"]
    );
    assert_eq!(
        s.origin_paths,
        ["/net/https/com.example.api/", "/net/http:8080/127.0.0.1/"]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Settings → Device access (Phase 6b Task 10, P21): one row per release source with an
/// Android permission. The release file declares only the calendar; the row carries the
/// declaration's permission name and disclosure, word for word.
#[test]
fn device_access_lists_calendar() {
    let rows = pidroid_core::ui::api::device_access();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.path, "/device/calendar");
    assert_eq!(row.title, "Calendar");
    assert_eq!(row.permission, "android.permission.READ_CALENDAR");
    let decl = pidroid_core::device::decl::sources()
        .get("/device/calendar")
        .and_then(|s| s.android_permission.clone())
        .expect("the calendar declares its permission");
    assert_eq!(row.disclosure, decl.disclosure);
    assert_eq!(
        row.disclosure,
        "PiDroid can let the agent read the calendars you choose. What it reads is sent to your \
         model provider. The agent cannot change your calendar. Android will ask you next."
    );
}
