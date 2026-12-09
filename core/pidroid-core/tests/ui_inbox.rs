//! The Inbox and the settings data on `App` (plan 1c Task 4): pending approvals and notices,
//! answers from the trusted UI, the platform's approval list, grants from a notice, and the
//! grants, activity, budget and secrets screens.

mod common;

use common::{script, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, keyed_row, test_config, TEST_KEY};
use pidroid_core::agent::{AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::{Capability, FsOp, Mode, Mount};
use pidroid_core::broker::{ApprovalAnswer, BrokerError, GrantScope, GrantSpec, Target};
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
const HOUR_MS: i64 = 3_600_000;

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
        i.approvals.len() == 1
    })
    .await
}

/// Parks the tool-write fixture's call and returns its approval's id.
async fn park(app: &App) -> String {
    let outcome = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    one_approval(app).await.approvals[0].id.clone()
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
    let a = &inbox.approvals[0];
    assert_eq!(a.tool, "write");
    // One line says it all: no detail fields for a file write.
    assert_eq!(a.what, "write wants to write files at /files/notes.md");
    assert_eq!(a.what_host, None);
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
        i.approvals.is_empty()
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

#[tokio::test]
async fn platform_gets_approvals() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WRITE), script(HELLO), script(TOOL_WRITE)],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (app, platform) = running(dir.path(), &server).await;
    let last = || platform.approvals.lock().unwrap().last().cloned();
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
    assert!(app.watch_inbox().borrow().approvals.is_empty());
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
    assert_eq!(
        n.capability.as_deref(),
        Some("fs:/files:write /files/x and below")
    );
    assert_eq!(
        n.body,
        "A request for \"fs:/files:write\" was refused because it could not be asked in a \
         chat. Allow it here for /files/x and below, or dismiss."
    );

    let res = app.grant_from_notice(n.id, GrantScope::Once).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");

    let before = app.grants().await.unwrap().len();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    // A double tap: one grant, the other tap refused.
    let (a, b) = within(
        "grants",
        futures::future::join(
            app.grant_from_notice(n.id, GrantScope::OneHour),
            app.grant_from_notice(n.id, GrantScope::OneHour),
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
    assert_eq!(g.capability, "fs:/files:write");
    assert_eq!(g.target, "/files/x and below");
    assert_eq!(g.mode, "allow");
    assert_eq!(g.scope, "1h");
    let exp = g.expires_ms.unwrap();
    assert!((exp - (now + HOUR_MS)).abs() < 60_000, "{exp} vs {now}");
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
            capability: Capability::Fs {
                mount: Mount::Workspace,
                op: FsOp::Write,
            },
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .await
        .unwrap();
    let grants = app.grants().await.unwrap();
    let g = grants.iter().find(|g| g.id == gid).expect("listed");
    assert_eq!(g.capability, "fs:/workspace:write");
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
    let rows = app.activity(50).await.unwrap();
    assert!(rows.len() <= 50);
    assert!(rows.windows(2).all(|w| w[0].id > w[1].id), "newest first");
    let answered = rows
        .iter()
        .find(|r| r.kind == "ApprovalAnswered")
        .expect("ApprovalAnswered");
    let detail: Value = serde_json::from_str(&answered.detail_json).unwrap();
    assert_eq!(detail["id"], json!(id));
    assert_eq!(detail["decision"], json!("deny"));

    // A provider key is changed only through the provider calls, never removed here; so is
    // any `provider-*` name, stored or not.
    for name in [key_name.as_str(), "provider-custom-x"] {
        let res = app.remove_secret(name).await;
        assert!(
            matches!(&res, Err(AppError::ProviderKey(m)) if m.ends_with("provider key; remove it in Settings → Providers")),
            "{name}: {res:?}"
        );
    }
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
    let req = json!({"kind": "fs", "mount": "/shared", "op": "read", "path": "/shared"});
    let verdict = app
        .with_agent(async |a| common::gate(a, "t1", json!([req])).await)
        .await
        .unwrap();
    assert_eq!(verdict["verdict"], "ask", "{verdict}");
    let inbox = one_approval(&app).await;
    let a = &inbox.approvals[0];
    assert_eq!(a.task_id, "t1");
    assert_eq!(a.what, format!("{} wants to read files at /shared", a.tool));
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
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    assert_eq!(*status.borrow_and_update(), AppStatus::MissingKey);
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
        capability: Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Write,
        },
        target: Target::Any,
        mode: Mode::Deny,
        scope: GrantScope::Always,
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
    assert_eq!(
        n.capability.as_deref(),
        Some("fs:/shared:read /shared/Photos/a.jpg and below")
    );
    // The same wording as the grants screen shows for the grant Always mints.
    assert!(
        n.body
            .contains("Allow it here for /shared/Photos/a.jpg and below, or dismiss."),
        "{}",
        n.body
    );
    let gid = app
        .grant_from_notice(n.id, GrantScope::Always)
        .await
        .unwrap();
    let grants = app.grants().await.unwrap();
    let g = grants.iter().find(|g| g.id == gid).unwrap();
    assert_eq!(g.capability, "fs:/shared:read");
    // The grants screen says what the notice card said.
    assert_eq!(g.target, "/shared/Photos/a.jpg and below");
    assert!(n.capability.as_deref().unwrap().ends_with(&g.target));
    let stored = app
        .with_agent(async |a| a.grants().list().unwrap())
        .await
        .unwrap();
    let stored = stored.iter().find(|g| g.id == gid).unwrap();
    assert_eq!(
        stored.target,
        Target::FsPrefix("/shared/Photos/a.jpg".into())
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
        .map(|n| n.capability.unwrap())
        .collect();
    shown.sort();
    assert_eq!(
        shown,
        [
            "fs:/shared:read /shared/Photos/a.jpg and below",
            "fs:/shared:read /shared/Photos/b.jpg and below"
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
    assert!(cards.iter().all(|c| c.capability.is_none()));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// `NoticeKind::ALL` (14 with `McpSignInNeeded`, preflight F13; 15 with `CalendarAccessOff`,
/// Phase 6 G1) lists the kind, so it is stored and read back by name.
#[tokio::test]
async fn notice_kinds_all() {
    assert_eq!(NoticeKind::ALL.len(), 15);
    assert!(NoticeKind::ALL.contains(&NoticeKind::CalendarAccessOff));
    assert!(NoticeKind::ALL.contains(&NoticeKind::McpSignInNeeded));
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

/// Calendars 2 `Work`, 3 `Personal` and 4 `Shared` (free/busy, so unchecked).
fn calendar_device() -> Arc<RecordingDevice> {
    let calendar = |id: &str, name: &str, access: i64| {
        json!({
            "id": id, "name": name, "account": "me@example.org", "accountType": "LOCAL",
            "color": -13_408_564, "primary": id == "2", "accessLevel": access, "visible": true,
        })
    };
    Arc::new(RecordingDevice::with_calendar(move |args| {
        Ok(match args["tool"].as_str() {
            Some("list") => json!({
                "calendars": [calendar("2", "Work", 700), calendar("3", "Personal", 700),
                              calendar("4", "Shared", 100)],
                "now": "2027-01-07T09:00:00+01:00", "timeZone": "Europe/Berlin",
            }),
            _ => json!({
                "events": [], "truncated": false, "missing": [],
                "now": "2027-01-07T09:00:00+01:00", "timeZone": "Europe/Berlin",
            }),
        })
    }))
}

/// A running app whose device has a calendar.
async fn calendar_app(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let mut cfg = test_config(dir, &server.origin());
    cfg.device = Some(calendar_device());
    running_with(cfg).await.0
}

/// A calendar read of task `t1`: it files a card and waits on it. The read's result.
async fn calendar_read(app: &App) -> Result<Value, String> {
    app.with_agent(async |a| {
        let gate = json!({"taskId": "t1", "tool": "calendar_events", "requests": []});
        let live = a
            .debug_host_call("broker_check", Message::json(gate.to_string()))
            .await
            .unwrap();
        let live: Value = serde_json::from_str(&live.json).unwrap();
        assert_eq!(live["verdict"], "allow", "{live}");
        let call = json!({
            "ext": "device", "op": "calendar.read", "call": live["lease"],
            "args": {"tool": "events", "from": "2027-01-07", "to": "2027-01-14"},
        });
        a.debug_host_call("device_call", Message::json(call.to_string()))
            .await
            .map(|m| serde_json::from_str(&m.json).unwrap())
    })
    .await
    .unwrap()
}

/// P14: the calendar card's line, its `range` field and its picker in the card's order.
#[tokio::test]
async fn calendar_card_fields() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = calendar_app(dir.path(), &server).await;
    let seen = async {
        let card = one_approval(&app).await.approvals[0].clone();
        app.answer_calendar_approval(&card.id, GrantScope::Once, vec!["2".into()])
            .await
            .unwrap();
        card
    };
    let (_, card) = tokio::join!(
        within("the read", calendar_read(&app)),
        within("card", seen)
    );
    assert_eq!(
        card.what,
        "calendar_events wants to read your calendar (events)"
    );
    let fields: Vec<(&str, &str)> = card
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.value.as_str()))
        .collect();
    assert!(fields.iter().any(|(n, _)| *n == "range"), "{fields:?}");
    let picker: Vec<(&str, &str, &str, bool, bool)> = card
        .calendars
        .iter()
        .map(|c| {
            (
                c.id.as_str(),
                c.name.as_str(),
                c.account.as_str(),
                c.selected,
                c.free_busy,
            )
        })
        .collect();
    assert_eq!(
        picker,
        [
            ("2", "Work", "me@example.org", true, false),
            ("3", "Personal", "me@example.org", true, false),
            ("4", "Shared", "me@example.org", false, true),
        ]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Every other card has no picker.
#[tokio::test]
async fn other_cards_have_no_calendars() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    park(&app).await;
    let inbox = one_approval(&app).await;
    assert!(inbox.approvals[0].calendars.is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// P5: the picker's answer grants the picked calendars only, in the answer's scope, and the
/// parked read goes on; a second answer is refused.
#[tokio::test]
async fn answer_calendar_approval_grants_picked() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = calendar_app(dir.path(), &server).await;
    let answered = async {
        let card = one_approval(&app).await.approvals[0].clone();
        within(
            "answer",
            app.answer_calendar_approval(&card.id, GrantScope::OneHour, vec!["2".into()]),
        )
        .await
        .unwrap();
        card
    };
    let (read, card) = tokio::join!(within("the read", calendar_read(&app)), answered);
    read.unwrap();
    let grants = app.grants().await.unwrap();
    let calendar: Vec<(&str, &str, &str)> = grants
        .iter()
        .filter(|g| g.capability == "device:calendar.read")
        .map(|g| (g.target.as_str(), g.mode.as_str(), g.scope.as_str()))
        .collect();
    assert_eq!(calendar, [("Calendar: Work", "allow", "1h")]);
    let again = app
        .answer_calendar_approval(&card.id, GrantScope::OneHour, vec!["2".into()])
        .await;
    assert!(again.is_err(), "{again:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A pick with no calendar, or one that is not on the card, grants nothing and leaves the card.
#[tokio::test]
async fn answer_calendar_approval_refuses_bad_picks() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = calendar_app(dir.path(), &server).await;
    let refused = async {
        let card = one_approval(&app).await.approvals[0].clone();
        for ids in [vec![], vec!["9".to_owned()]] {
            let res = app
                .answer_calendar_approval(&card.id, GrantScope::OneHour, ids)
                .await;
            assert!(res.is_err(), "{res:?}");
        }
        assert_eq!(app.watch_inbox().borrow().approvals.len(), 1);
        assert!(app.grants().await.unwrap().is_empty());
        // Deny, so the parked read ends.
        app.answer_approval(&card.id, ApprovalAnswer::Deny(GrantScope::Once))
            .await
            .unwrap();
    };
    let (read, ()) = tokio::join!(
        within("the read", calendar_read(&app)),
        within("refused", refused)
    );
    assert!(read.unwrap_err().starts_with("CapabilityDenied"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// P18, Copy: the `CalendarAccessOff` notice's text, with no action.
#[tokio::test]
async fn calendar_access_off_notice_text() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = running(dir.path(), &server).await;
    let store = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    store
        .add_notice(NoticeKind::CalendarAccessOff, json!({}))
        .unwrap();
    drop(store);
    let mut inbox = app.watch_inbox();
    let inbox = until("the notice", &mut inbox, |i: &Arc<UiInbox>| {
        i.notices.iter().any(|n| n.kind == "CalendarAccessOff")
    })
    .await;
    let n = inbox
        .notices
        .iter()
        .find(|n| n.kind == "CalendarAccessOff")
        .unwrap();
    assert_eq!(n.title, "Calendar access is off");
    assert_eq!(
        n.body,
        "The agent tried to read your calendar. Turn it on in Settings → Calendar."
    );
    assert!(n.capability.is_none() && n.extension.is_none() && n.mcp_server.is_none());
    within("shutdown", app.shutdown()).await.unwrap();
}
