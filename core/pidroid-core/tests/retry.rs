//! Failed runs (plan 1d Task 12): Retry from `pi.live.runFailure` and a Durable `continue`, in
//! the conversation and the Inbox; a `RunFailed` notice per run ended by crashes or a fault.

use crate::common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiInbox, UiNotice};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};
use tokio::sync::{watch, Notify};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const HELLO_TEXT: &str = "Hello there.";
/// The first listed conversation (Durable's root, 1, is hidden: plan 2a Task 0).
const FIRST: &str = "2";
/// Model requests one failing run makes: the first and Durable's 3 retries (`settings.retry`).
const ATTEMPTS: usize = 4;
const INTERRUPTED_BODY: &str =
    "PiDroid stopped while the model was answering, and its retries ran out. Retry it, or dismiss.";

fn hello() -> Vec<Step> {
    let mut steps: Vec<Step> = HELLO
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// A request that starts streaming and then stalls.
fn stalled() -> Vec<Step> {
    let mut steps: Vec<Step> = HELLO
        .split_inclusive("\n\n")
        .take(3)
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::Sleep(Duration::from_secs(600)));
    steps
}

fn error_500() -> Vec<Step> {
    vec![
        Step::Status(500),
        Step::Header("content-type", "application/json".into()),
        Step::Chunk(br#"{"type":"error","error":{"type":"api_error","message":"boom"}}"#.to_vec()),
        Step::End,
    ]
}

/// The model answers `scripts` in order, the last one for every later request.
async fn server(scripts: Vec<Vec<Step>>) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// `ATTEMPTS` errors (one run that ends `model_error`), then hello.
async fn failing_then_hello(first: Vec<Step>) -> ScriptedServer {
    let mut scripts = vec![first];
    scripts.extend((1..ATTEMPTS).map(|_| error_500()));
    scripts.push(hello());
    server(scripts).await
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(120), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish in time"))
}

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    // `run_failed` takes listed conversations only.
    let mut list = app.watch_conversations();
    until("root listed", &mut list, |l| !l.is_empty()).await;
    app
}

/// Waits (at most 60 s) until `rx`'s value satisfies `ok`, and returns it.
async fn until<T: std::fmt::Debug>(
    what: &str,
    rx: &mut watch::Receiver<Arc<T>>,
    ok: impl Fn(&T) -> bool,
) -> Arc<T> {
    let res = tokio::time::timeout(Duration::from_secs(60), rx.wait_for(|v| ok(v)))
        .await
        .map(|r| r.map(|v| v.clone()));
    match res {
        Ok(Ok(v)) => v,
        _ => panic!("{what}: not seen in time; last {:?}", *rx.borrow()),
    }
}

async fn requests_at_least(server: &ScriptedServer, n: usize) {
    within("model request", async {
        while server.requests().len() < n {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

fn run_failed(inbox: &UiInbox) -> Vec<UiNotice> {
    inbox
        .notices
        .iter()
        .filter(|n| n.kind == "RunFailed")
        .cloned()
        .collect()
}

async fn transcript(app: &App, id: &str) -> Vec<(String, String)> {
    app.with_agent(async |a| a.transcript_of(Some(id)).await)
        .await
        .unwrap()
        .unwrap()
}

/// `run_failed` (or any host fn) called as the runtime would; `Err` with its error text.
async fn host_call(app: &App, name: &str, args: Value) -> Result<String, String> {
    let out = app
        .with_agent(async |a| {
            a.debug_host_call(name, Message::json(args.to_string()))
                .await
        })
        .await
        .unwrap()?;
    if out.json.contains("\"error\"") {
        Err(out.json)
    } else {
        Ok(out.json)
    }
}

/// Root's run is cut off by a runtime crash on every attempt until Durable's retries run out:
/// it ends `interrupted`, the Inbox gets one `RunFailed` notice and the feed shows the failure.
#[tokio::test]
async fn interrupted_run_offers_retry() {
    let server = server(vec![stalled()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let mut live = app.watch_live();
    let a = app.clone();
    let turn = tokio::spawn(async move { a.submit_text("hello", vec![]).await });
    let mut crashes = 0;
    loop {
        requests_at_least(&server, crashes + 1).await;
        // The partial is committed before the crash.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        app.with_agent(async |a| a.debug_poison_runtime().await)
            .await
            .unwrap()
            .unwrap();
        // As the platform does once the process is back (an alarm, the app opened).
        app.alarm();
        crashes += 1;
        // Either the next attempt's request, or the run ends.
        let failed = within("next attempt or failure", async {
            loop {
                if live.borrow().failure.is_some() {
                    return true;
                }
                if server.requests().len() > crashes {
                    return false;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        if failed {
            break;
        }
        assert!(crashes < 10, "the run never failed");
    }
    assert_eq!(crashes, ATTEMPTS, "the first attempt and 3 retries");
    let l = until("failure shown", &mut live, |l| {
        l.failure.is_some() && !l.busy
    })
    .await;
    assert!(
        l.failure.as_deref().unwrap().starts_with("interrupted"),
        "{l:?}"
    );
    let mut inbox = app.watch_inbox();
    let i = until("notice", &mut inbox, |i| !run_failed(i).is_empty()).await;
    let notices = run_failed(&i);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].title, "A reply was cut off");
    assert_eq!(notices[0].body, INTERRUPTED_BODY);
    turn.abort();
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A `task_interrupted` report on a tool call whose run went on (it answered) adds no notice.
#[tokio::test]
async fn report_without_failure_adds_nothing() {
    let server = server(vec![hello()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let out = within("submit", app.submit_text("hello", vec![])).await;
    assert_eq!(out.unwrap(), SubmitOutcome::Answered);
    let report = json!({
        "kind": "task_interrupted",
        "task": {"id": 7, "kind": "pi.tool", "conversationId": 2},
        "reason": "restart_limit",
        "restarts": 10,
    });
    let body =
        format!(r#"const m = await import("agent"); await m.debugReport({report}); return "ok";"#);
    let res = app
        .with_agent(async |a| a.debug_eval(&body).await)
        .await
        .unwrap();
    assert_eq!(res.unwrap(), "\"ok\"");
    let inbox = app.watch_inbox().borrow().clone();
    assert!(run_failed(&inbox).is_empty(), "{inbox:?}");
    let notices = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    assert!(notices.iter().all(|n| n.kind != NoticeKind::RunFailed));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A submit that ends `Unanswered` (the model errs until Durable's retries end); once the
/// model answers again, Retry gives the conversation its answer.
#[tokio::test]
async fn retry_continues_conversation() {
    let server = failing_then_hello(error_500()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let res = within("submit", app.submit_text("hello", vec![])).await;
    // Admitted, then failed: the runtime's `Unanswered: …`, which the UI shows as `Failed` (P19).
    let err = res.unwrap_err().to_string();
    assert!(err.contains("Unanswered: "), "{err}");
    assert_eq!(server.requests().len(), ATTEMPTS);
    let mut live = app.watch_live();
    until("failure", &mut live, |l| l.failure.is_some() && !l.busy).await;

    within("retry", app.retry_conversation(FIRST))
        .await
        .unwrap();
    assert_eq!(
        transcript(&app, FIRST).await,
        vec![
            ("user".to_string(), "hello".to_string()),
            ("assistant".to_string(), HELLO_TEXT.to_string()),
        ]
    );
    until("failure cleared", &mut live, |l| l.failure.is_none()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An input queued behind the failed run stays in `pi.inbox` (`afterFailedRun: "keep"`), and
/// the retry places it and answers it.
#[tokio::test]
async fn retry_places_kept_inputs() {
    let gate = Arc::new(Notify::new());
    let mut first = error_500();
    first.insert(2, Step::Gate(gate.clone()));
    let server = failing_then_hello(first).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let a = app.clone();
    let one = tokio::spawn(async move { a.submit_text("first", vec![]).await });
    requests_at_least(&server, 1).await;
    let a = app.clone();
    let two = tokio::spawn(async move { a.submit_text("second", vec![]).await });
    // The second input queues behind the busy run.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    gate.notify_one();
    let res = within("first", one).await.unwrap();
    assert!(res.is_err(), "{res:?}");
    let mut live = app.watch_live();
    until("failure", &mut live, |l| l.failure.is_some() && !l.busy).await;
    // Its send ends: it waits for a Retry that may never come.
    let res = within("second", two).await.unwrap();
    assert_eq!(res.unwrap(), SubmitOutcome::Parked);

    within("retry", app.retry_conversation(FIRST))
        .await
        .unwrap();
    assert_eq!(
        transcript(&app, FIRST).await,
        vec![
            ("user".to_string(), "first".to_string()),
            ("user".to_string(), "second".to_string()),
            ("assistant".to_string(), HELLO_TEXT.to_string()),
        ]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Retry on a running conversation is `Invalid` (busy); on one with no failure, `Invalid`
/// (`Nothing to retry`).
#[tokio::test]
async fn busy_and_nothing_to_retry() {
    let gate = Arc::new(Notify::new());
    let mut held = vec![Step::Gate(gate.clone())];
    held.extend(hello());
    let server = server(vec![held, hello()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let res = within("retry idle", app.retry_conversation(FIRST)).await;
    match res {
        Err(AppError::Invalid(m)) => assert_eq!(m, "Nothing to retry"),
        r => panic!("{r:?}"),
    }
    let a = app.clone();
    let turn = tokio::spawn(async move { a.submit_text("hello", vec![]).await });
    requests_at_least(&server, 1).await;
    let res = within("retry busy", app.retry_conversation(FIRST)).await;
    match res {
        Err(AppError::Invalid(m)) => {
            assert_eq!(m, "The conversation is busy. Try again when it is idle.")
        }
        r => panic!("{r:?}"),
    }
    // A folder change would reach the turn under way: refused the same way.
    let res = within("folder busy", app.set_conversation_folder(FIRST, "/files")).await;
    match res {
        Err(AppError::Invalid(m)) => {
            assert_eq!(m, "The conversation is busy. Try again when it is idle.")
        }
        r => panic!("{r:?}"),
    }
    // From the Inbox: busy keeps the notice.
    host_call(
        &app,
        "run_failed",
        json!({"conversationId": FIRST, "taskId": "9", "reason": "faulted"}),
    )
    .await
    .unwrap();
    let notices = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    let res = within("retry notice busy", app.retry_notice(notices[0].id)).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    let left = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(left.len(), 1, "kept: {left:?}");
    gate.notify_one();
    assert_eq!(
        within("turn", turn).await.unwrap().unwrap(),
        SubmitOutcome::Answered
    );
    let res = within("retry answered", app.retry_conversation(FIRST)).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    let res = within("retry bad id", app.retry_conversation("x<")).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// With the list full, `run_failed` takes an unlisted conversation the storage holds, and no
/// other id: not root, not one that does not exist.
#[tokio::test]
async fn run_failed_with_a_full_list_takes_only_conversations_that_exist() {
    let server = server(vec![hello()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    host_call(&app, "ui_conversations", json!({"items": [], "full": true}))
        .await
        .unwrap();
    let report = |id: &str| json!({"conversationId": id, "taskId": "5", "reason": "faulted"});
    for bad in ["1", "999"] {
        let res = host_call(&app, "run_failed", report(bad)).await;
        assert!(res.is_err(), "{bad}: {res:?}");
    }
    host_call(&app, "run_failed", report(FIRST)).await.unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
}

/// `run_failed` takes only a decimal conversation id, a bounded task id and one of the three
/// reasons; one notice per task id.
#[tokio::test]
async fn run_failed_args_checked() {
    let server = server(vec![hello()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    for bad in [
        json!({"conversationId": FIRST, "taskId": "5", "reason": "oops"}),
        json!({"conversationId": "2<", "taskId": "5", "reason": "faulted"}),
        json!({"conversationId": FIRST, "taskId": "5\n<b>", "reason": "faulted"}),
        json!({"conversationId": FIRST, "reason": "faulted"}),
        // Not listed.
        json!({"conversationId": "999", "taskId": "5", "reason": "faulted"}),
    ] {
        let res = host_call(&app, "run_failed", bad.clone()).await;
        assert!(res.is_err(), "{bad}: {res:?}");
    }
    let notices = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    assert!(notices.is_empty(), "{notices:?}");

    let good = json!({"conversationId": FIRST, "taskId": "5", "reason": "restart_limit"});
    for _ in 0..2 {
        host_call(&app, "run_failed", good.clone()).await.unwrap();
    }
    let mut inbox = app.watch_inbox();
    let i = until("notice", &mut inbox, |i| !run_failed(i).is_empty()).await;
    let n = run_failed(&i);
    assert_eq!(n.len(), 1, "one per task id: {n:?}");
    assert_eq!(
        n[0].body,
        "The reply kept crashing PiDroid and was stopped. Retry it, or dismiss."
    );
    // One open notice per conversation: the next failed run's replaces it.
    let other = json!({"conversationId": FIRST, "taskId": "6", "reason": "faulted"});
    host_call(&app, "run_failed", other.clone()).await.unwrap();
    let i = until("replaced", &mut inbox, |i| {
        run_failed(i).iter().all(|n| n.body.contains("an error"))
    })
    .await;
    let n = run_failed(&i);
    assert_eq!(n.len(), 1, "{n:?}");
    assert_eq!(
        n[0].body,
        "The reply stopped because of an error. Retry it, or dismiss."
    );
    // Task ids already seen add nothing, dismissed or not.
    host_call(&app, "run_failed", good).await.unwrap();
    host_call(&app, "run_failed", other).await.unwrap();
    let notices = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].detail["taskId"], "6");
    // Nothing to retry in root: the failure is resolved, so the notice is dismissed.
    within("retry notice", app.retry_notice(n[0].id))
        .await
        .unwrap();
    until("dismissed", &mut inbox, |i| run_failed(i).is_empty()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A retry from the Inbox whose run fails again: the new run's notice (reported while the
/// retry still runs, before the old notice is dismissed) is the conversation's one open notice.
#[tokio::test]
async fn retry_notice_failing_again_keeps_new_notice() {
    let gate = Arc::new(Notify::new());
    let mut held = error_500();
    held.insert(2, Step::Gate(gate.clone()));
    // The first run fails (`ATTEMPTS` errors); the retry's first request is held, then fails.
    let mut scripts: Vec<Vec<Step>> = (0..ATTEMPTS).map(|_| error_500()).collect();
    scripts.push(held);
    scripts.push(error_500());
    let server = server(scripts).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let res = within("submit", app.submit_text("hello", vec![])).await;
    assert!(res.is_err(), "{res:?}");
    host_call(
        &app,
        "run_failed",
        json!({"conversationId": FIRST, "taskId": "77", "reason": "faulted"}),
    )
    .await
    .unwrap();
    let mut inbox = app.watch_inbox();
    let i = until("notice", &mut inbox, |i| !run_failed(i).is_empty()).await;
    let old = run_failed(&i)[0].id;
    let a = app.clone();
    let retry = tokio::spawn(async move { a.retry_notice(old).await });
    requests_at_least(&server, ATTEMPTS + 1).await;
    // The retry's run fails; its report arrives before `retry_notice` dismisses the old notice.
    host_call(
        &app,
        "run_failed",
        json!({"conversationId": FIRST, "taskId": "78", "reason": "interrupted"}),
    )
    .await
    .unwrap();
    gate.notify_one();
    let res = within("retry notice", retry).await.unwrap();
    assert!(res.is_err(), "the retry failed again: {res:?}");
    let notices = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].detail["taskId"], "78");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Only a `RunFailed` notice retries.
#[tokio::test]
async fn retry_other_kinds_invalid() {
    let server = server(vec![hello()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let store = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let cap = store.add_notice(NoticeKind::BudgetCap, json!({})).unwrap();
    drop(store);
    let res = within("retry", app.retry_notice(cap)).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    let res = within("retry unknown", app.retry_notice(999_999)).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Retry from the Inbox: a failed run's notice retries its conversation and is dismissed.
#[tokio::test]
async fn retry_notice_retries_and_dismisses() {
    let server = failing_then_hello(error_500()).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let res = within("submit", app.submit_text("hello", vec![])).await;
    assert!(res.is_err(), "{res:?}");
    // A `model_error` run gets no notice of its own; one as the runtime reports a fault.
    let task = "77";
    host_call(
        &app,
        "run_failed",
        json!({"conversationId": FIRST, "taskId": task, "reason": "faulted"}),
    )
    .await
    .unwrap();
    let mut inbox = app.watch_inbox();
    let i = until("notice", &mut inbox, |i| !run_failed(i).is_empty()).await;
    let id = run_failed(&i)[0].id;
    within("retry notice", app.retry_notice(id)).await.unwrap();
    until("dismissed", &mut inbox, |i| run_failed(i).is_empty()).await;
    assert_eq!(transcript(&app, FIRST).await.len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A Retry from the Inbox refused because the conversation's model is gone keeps the notice
/// (like busy): the user picks a model in the chat, then retries from it.
#[tokio::test]
async fn retry_notice_model_unavailable_keeps_notice() {
    let server = server(vec![hello()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    host_call(
        &app,
        "run_failed",
        json!({"conversationId": FIRST, "taskId": "9", "reason": "faulted"}),
    )
    .await
    .unwrap();
    app.with_agent(async |a| {
        a.debug_call("agent", "debugConfigureModel", r#"["2","claude-gone"]"#)
            .await
    })
    .await
    .unwrap()
    .unwrap();
    let notices = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    let res = within("retry notice", app.retry_notice(notices[0].id)).await;
    assert!(
        matches!(res, Err(AppError::ModelUnavailable { ref model_id, default: false, .. }) if model_id == "claude-gone"),
        "{res:?}"
    );
    let left = app
        .with_agent(async |a| a.notices())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(left.len(), 1, "kept: {left:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}
