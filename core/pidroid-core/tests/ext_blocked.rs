//! Plan 2b Task 8 (plan 2a P21): turning an extension off leaves its own durable task kinds
//! without a definition, so their tasks cannot run (upstream `missing_task`). One
//! `TasksBlocked` Inbox notice covers them all; its trusted **Stop them** aborts each with
//! upstream `Harness.abortTask` (settled `orphaned`), and turning the extension on again lets
//! them run. The `sleeper` fixture's `nap` tool starts a background `sleeper.nap` task that
//! sleeps the given milliseconds.

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, AgentError, BootGate, SubmitOutcome, STILL_LOADING};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::convert::{ConvertError, Converter, Op};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{api_stamp, read_draft, ExtensionStore};
use pidroid_core::policy::{Notice, NoticeKind, PolicyStore};
use pidroid_core::ui::api::types::UiInbox;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TITLE: &str = "Tasks are waiting for an extension";

/// Installs the `sleeper` fixture in data directory `dir` (no agent running), active; `stale`
/// gives it the tests stamp `old` (PiDroid was updated since its tests passed).
fn install_sleeper(dir: &Path, stale: bool) {
    let snap =
        read_draft(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/sleeper"))
            .unwrap();
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    let store = ExtensionStore::new(data, policy).unwrap();
    let id = store.stage(&snap, "{}", api_stamp()).unwrap();
    let v = store.install(&id).unwrap();
    store.set_active(&v.name, Some(&v.version)).unwrap();
    if stale {
        store.set_tests_stamp(&v.name, &v.version, "old").unwrap();
    }
}

fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// One Anthropic SSE answer that calls `nap` with `ms`.
fn nap_sse(ms: u64) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"nap","input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":json!({"ms": ms}).to_string()}}),
        ),
        ev("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

/// The model server: a turn that calls `nap` with `ms` and answers, then `more` plain answers.
async fn model(ms: u64, more: usize) -> ScriptedServer {
    let mut scripts = vec![script(&nap_sse(ms)), script(HELLO)];
    scripts.extend((0..more).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(120), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 120 s"))
}

async fn running(cfg: AgentConfig) -> Arc<App> {
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

async fn inbox_until(app: &App, what: &str, ok: impl Fn(&UiInbox) -> bool) -> Arc<UiInbox> {
    let mut rx = app.watch_inbox();
    let res = tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|i| ok(i)))
        .await
        .map(|r| r.map(|v| v.clone()));
    match res {
        Ok(Ok(v)) => v,
        _ => panic!("{what}: not seen within 10 s; last {:?}", *rx.borrow()),
    }
}

fn blocked_notices(notices: &[Notice]) -> Vec<Notice> {
    notices
        .iter()
        .filter(|n| n.kind == NoticeKind::TasksBlocked)
        .cloned()
        .collect()
}

/// Runtime export `export` of the agent, with no arguments, as JSON.
async fn call(agent: &Agent, export: &str) -> Value {
    let out = agent.debug_call("agent", export, "[]").await.unwrap();
    serde_json::from_str(&out).unwrap()
}

/// Task `id`'s status (`sleeping`, `pending`, `terminal:orphaned`, …).
async fn task_status(agent: &Agent, id: &str) -> String {
    let out = agent
        .debug_call("agent", "debugTaskStatus", &json!([id]).to_string())
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

/// Submits the turn whose model calls `nap`; the nap task's id.
async fn nap(app: &App) -> String {
    let outcome = within("submit", app.submit_text("nap", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let results: Vec<String> = app
        .with_agent(async |a| {
            serde_json::from_str(
                &a.debug_call("agent", "debugToolResults", "[]")
                    .await
                    .unwrap(),
            )
            .unwrap()
        })
        .await
        .unwrap();
    let last = results.last().cloned().unwrap_or_default();
    last.strip_prefix("napping as task ")
        .unwrap_or_else(|| panic!("{last}"))
        .to_string()
}

/// Starts an app over a data directory with `sleeper` installed, naps (for as long as
/// `server` says) and turns `sleeper` off; waits for the one `TasksBlocked` notice. The app, the task and the notice id.
async fn nap_then_turn_off(dir: &Path, server: &ScriptedServer) -> (Arc<App>, String, i64) {
    install_sleeper(dir, false);
    let app = running(test_config(dir, &server.origin())).await;
    let task = nap(&app).await;
    within("turn off", app.set_extension_active("sleeper".into(), None))
        .await
        .unwrap();
    let inbox = inbox_until(&app, "the blocked-tasks notice", |i| {
        i.notices.iter().any(|n| n.kind == "TasksBlocked")
    })
    .await;
    let shown: Vec<_> = inbox
        .notices
        .iter()
        .filter(|n| n.kind == "TasksBlocked")
        .collect();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].title, TITLE);
    assert!(
        shown[0].body.starts_with(
            "1 task cannot run because the extension that runs them is off or no longer \
                 defines them."
        ),
        "{}",
        shown[0].body
    );
    let notices = app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap();
    let blocked = blocked_notices(&notices);
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].detail, json!({"count": 1}));
    (app, task, blocked[0].id)
}

#[tokio::test]
async fn turning_off_offers_to_stop_blocked_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(60_000, 0).await;
    let (app, task, _) = nap_then_turn_off(dir.path(), &server).await;
    app.with_agent(async |a| {
        assert_eq!(call(a, "blockedTasks").await, json!(1));
        assert_eq!(task_status(a, &task).await, "sleeping");
    })
    .await
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn stop_them_aborts_and_dismisses() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(60_000, 1).await;
    let (app, task, id) = nap_then_turn_off(dir.path(), &server).await;
    // Only that notice stops tasks.
    let err = app.stop_blocked_tasks(id + 1000).await.unwrap_err();
    assert!(
        err.to_string().contains("only a blocked-tasks notice"),
        "{err}"
    );
    within("stop", app.stop_blocked_tasks(id)).await.unwrap();
    app.with_agent(async |a| {
        assert_eq!(call(a, "blockedTasks").await, json!(0));
        assert_eq!(task_status(a, &task).await, "terminal:orphaned");
        assert!(blocked_notices(&a.notices().unwrap()).is_empty());
    })
    .await
    .unwrap();
    inbox_until(&app, "the notice gone", |i| {
        i.notices.iter().all(|n| n.kind != "TasksBlocked")
    })
    .await;
    let outcome = within("a new turn", app.submit_text("again", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn turning_on_again_clears_the_notice() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(60_000, 0).await;
    let (app, task, _) = nap_then_turn_off(dir.path(), &server).await;
    within(
        "turn on",
        app.set_extension_active("sleeper".into(), Some("1.0.0".into())),
    )
    .await
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    // Restarted as a bare agent: an app would resume, which stays awake for a sleep due
    // within its grace window (the 60 s nap) and so holds up the shutdown.
    let agent = start(test_config(dir.path(), &server.origin())).await;
    within("re-tests", agent.debug_retests_done()).await;
    // Its definition is back: the nap sleeps on, no longer blocked.
    assert_eq!(call(&agent, "blockedTasks").await, json!(0));
    assert_eq!(task_status(&agent, &task).await, "sleeping");
    assert!(blocked_notices(&agent.notices().unwrap()).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Fix wave M3: a dismissed notice does not come back for the same blocked tasks when they are
/// counted again (here at the next start); `PolicyStore::sync_blocked_notice` brings it back
/// only for more.
#[tokio::test]
async fn dismissed_notice_stays_dismissed() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(60_000, 0).await;
    let (app, task, id) = nap_then_turn_off(dir.path(), &server).await;
    within("dismiss", app.dismiss_notice(id)).await.unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let agent = start(test_config(dir.path(), &server.origin())).await;
    within("re-tests", agent.debug_retests_done()).await;
    assert_eq!(call(&agent, "blockedTasks").await, json!(1));
    assert_eq!(task_status(&agent, &task).await, "sleeping");
    assert!(blocked_notices(&agent.notices().unwrap()).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A version waiting for its re-test is not loaded at boot, yet its tasks are not offered for
/// stopping: Stop them on a notice left open by an earlier session is refused and aborts
/// nothing, and the notice is decided once the pass ends (here it passes, so it goes).
#[tokio::test]
async fn no_notice_while_retest_pending() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(60_000, 0).await;
    install_sleeper(dir.path(), false);
    let app = running(test_config(dir.path(), &server.origin())).await;
    let task = nap(&app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    // PiDroid was updated: `sleeper` waits for its re-test, which is held.
    {
        let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
        let store = ExtensionStore::new(data, policy).unwrap();
        store.set_tests_stamp("sleeper", "1.0.0", "old").unwrap();
    }
    // A notice left open by an earlier session.
    let notice = open_notice(dir.path());
    let gate = BootGate::default();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_ext_tests_hold = Some(gate.clone());
    let agent = start(cfg).await;
    within("the held run", gate.reached.notified()).await;
    // Not loaded: its sleeping nap has no definition, but no notice yet.
    assert!(!agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("sleeper"));
    assert_eq!(call(&agent, "blockedTasks").await, json!(1));
    assert_eq!(blocked_notices(&agent.notices().unwrap()).len(), 1);
    // Stop them is refused while sleeper waits for its re-test: nothing is aborted.
    let err = agent.stop_blocked_tasks(notice).await.unwrap_err();
    assert!(err.to_string().contains(STILL_LOADING), "{err}");
    assert_eq!(task_status(&agent, &task).await, "sleeping");
    assert_eq!(blocked_notices(&agent.notices().unwrap()).len(), 1);
    gate.release.notify_one();
    within("re-tests", agent.debug_retests_done()).await;
    assert!(agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("sleeper"));
    assert_eq!(call(&agent, "blockedTasks").await, json!(0));
    assert_eq!(task_status(&agent, &task).await, "sleeping");
    // Loaded and passed: nothing is blocked, so the pass's end dismissed the old notice.
    assert!(blocked_notices(&agent.notices().unwrap()).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A version that could not be loaded this time (the converter stays busy) is still on: its
/// nap gets no notice and Stop them is refused.
#[tokio::test]
async fn not_loaded_this_time_is_not_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(60_000, 0).await;
    install_sleeper(dir.path(), false);
    let app = running(test_config(dir.path(), &server.origin())).await;
    let task = nap(&app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    // Not transpiled yet, and the converter refuses every run.
    std::fs::remove_dir_all(dir.path().join("cache/ext-js")).unwrap();
    let notice = open_notice(dir.path());
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.converter = Arc::new(BusyConverter);
    let agent = start(cfg).await;
    within("re-tests", agent.debug_retests_done()).await;
    assert!(!agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("sleeper"));
    assert_eq!(call(&agent, "blockedTasks").await, json!(1));
    let err = agent.stop_blocked_tasks(notice).await.unwrap_err();
    assert!(err.to_string().contains(STILL_LOADING), "{err}");
    assert_eq!(task_status(&agent, &task).await, "sleeping");
    within("close", agent.close()).await.unwrap();

    // Without the old notice, none is added either.
    let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data).unwrap();
    policy.dismiss_notice(notice).unwrap();
    drop(policy);
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.converter = Arc::new(BusyConverter);
    let agent = start(cfg).await;
    within("re-tests", agent.debug_retests_done()).await;
    assert!(blocked_notices(&agent.notices().unwrap()).is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A converter that is always busy.
struct BusyConverter;

impl Converter for BusyConverter {
    fn run(&self, _: Op, _: &[u8], _: usize, _: Duration) -> Result<Vec<u8>, ConvertError> {
        Err(ConvertError::Busy)
    }
}

/// Adds a `TasksBlocked` notice to data directory `dir` (no agent running), as an earlier
/// session left it; its id.
fn open_notice(dir: &Path) -> i64 {
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data).unwrap();
    policy
        .add_notice(NoticeKind::TasksBlocked, json!({"count": 1}))
        .unwrap()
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
