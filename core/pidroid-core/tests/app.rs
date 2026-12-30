//! The per-process `App` and the wake plan (Task 3).

use crate::common;

use common::{script, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, keyed_row, test_config, TEST_KEY};
use pidroid_core::agent::{
    AgentConfig, AgentError, AgentState, BootGate, SubmitOutcome, WakeState,
};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{schedule_runs, schedules, Verb};
use pidroid_core::broker::{Clock, GrantScope, GrantSpec, ManualClock, SystemClock};
use pidroid_core::datadir::DataDir;
use pidroid_core::device::RecordingDevice;
use pidroid_core::policy::NoticeKind;
use pidroid_core::ui::api::types::UiConversation;
use pidroid_core::waker::{
    capped, plan, RecordingPlatform, WakePlan, AWAKE_CAP_MS, GRACE_MS, HEARTBEAT_MS,
    MAX_FAILED_RESUMES, WAKELOCK_CAP_MS,
};
use serde_json::json;
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
/// No request reaches it; for apps that never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// The hello answer after a `stall` before its first chunk.
fn stalled_hello(stall: Duration) -> Vec<Step> {
    let mut steps = vec![Step::Sleep(stall)];
    steps.extend(script(FIXTURE));
    steps
}

fn app_with(agent: AgentConfig, tick: Duration) -> (Arc<App>, Arc<RecordingPlatform>) {
    let platform = RecordingPlatform::new();
    let app = App::new(AppConfig {
        tick,
        ..AppConfig::new(agent, platform.clone())
    });
    (app, platform)
}

fn plans(p: &RecordingPlatform) -> Vec<WakePlan> {
    p.plans.lock().unwrap().clone()
}

/// Waits until the last applied plan is `want`.
async fn last_plan_becomes(app: &App, want: WakePlan) {
    within("plan", async {
        while app.last_plan() != Some(want) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

fn now_ms() -> u64 {
    SystemClock.now_ms()
}

#[test]
fn plan_rules() {
    let now = 1_000_000;
    let active = WakeState {
        active: true,
        at_ms: None,
        ..WakeState::IDLE
    };
    let idle_at = |at| WakeState {
        active: false,
        at_ms: Some(at),
        ..WakeState::IDLE
    };
    let awake = |alarm| WakePlan {
        service: true,
        wakelock_ms: Some(WAKELOCK_CAP_MS),
        alarm_at_ms: Some(alarm),
    };
    let alarm_only = |alarm| WakePlan {
        service: false,
        wakelock_ms: None,
        alarm_at_ms: Some(alarm),
    };
    assert_eq!(
        WakePlan::OFF,
        WakePlan {
            service: false,
            wakelock_ms: None,
            alarm_at_ms: None,
        }
    );
    // paused
    assert_eq!(plan(active, now, true), WakePlan::OFF);
    assert_eq!(plan(idle_at(now + 10), now, true), WakePlan::OFF);
    // active
    assert_eq!(plan(active, now, false), awake(now + HEARTBEAT_MS));
    // active with a sleep due too: still the heartbeat
    let active_at = WakeState {
        active: true,
        at_ms: Some(now + 5_000_000),
        ..WakeState::IDLE
    };
    assert_eq!(plan(active_at, now, false), awake(now + HEARTBEAT_MS));
    // idle, due within the grace window (boundary included)
    assert_eq!(plan(idle_at(now + 1), now, false), awake(now + 1));
    assert_eq!(
        plan(idle_at(now + GRACE_MS), now, false),
        awake(now + 120_000)
    );
    // idle, later
    assert_eq!(
        plan(idle_at(now + GRACE_MS + 1), now, false),
        alarm_only(now + 120_001)
    );
    // idle, nothing due
    assert_eq!(plan(WakeState::IDLE, now, false), WakePlan::OFF);
    // idle, `at` already past (stale or forged): due now, no underflow
    assert_eq!(plan(idle_at(now - 5_000), now, false), awake(now - 5_000));
    assert_eq!(plan(idle_at(0), now, false), awake(0));
}

#[tokio::test]
async fn start_without_key_runs_and_disarms() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(
        config_without_key(dir.path(), NO_SERVER),
        Duration::from_secs(30),
    );
    let status = within("start", app.start(false)).await;
    assert_eq!(status, AppStatus::Running);
    assert_eq!(app.status(), AppStatus::Running);
    last_plan_becomes(&app, WakePlan::OFF).await;
}

/// The budget and its Copy line come from the data dir while no agent runs, so the Providers
/// page can show the line under the key field.
#[tokio::test]
async fn budget_reads_without_an_agent() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(
        config_without_key(dir.path(), NO_SERVER),
        Duration::from_secs(30),
    );
    assert_eq!(within("start", app.start(true)).await, AppStatus::Paused);
    let line = "PiDroid stops calling AI providers after 300 requests or 100 MB a day. \
                This is not a limit in money. Change it in Settings \u{2192} Budgets.";
    assert_eq!(app.budget_line().await.unwrap(), line);
    let b = app.budget().await.unwrap();
    assert_eq!((b.requests, b.limit_requests), (0, Some(300)));
    assert_eq!(b.limit_bytes, Some(100 << 20));
    assert_eq!(b.budget_line, line);
    assert_eq!(b.usage_json, "{}");
}

/// The destinations of the secret the `git` and `github` built-ins declare.
fn github_origins() -> Vec<String> {
    vec!["https://api.github.com".into(), "https://github.com".into()]
}

/// A built-in's declared secret is offered and sealed while no agent runs: it is shown saved, the sealed
/// file never holds it in the clear, and a value the rule refuses stores nothing and is not echoed.
#[tokio::test]
async fn a_declared_secret_is_sealed_without_an_agent() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(
        config_without_key(dir.path(), NO_SERVER),
        Duration::from_secs(30),
    );
    assert_eq!(within("start", app.start(true)).await, AppStatus::Paused);
    let declared = app.declared_secrets().await.unwrap();
    let github = declared.iter().find(|s| s.name == "github-token").unwrap();
    assert_eq!(github.origins, github_origins());
    assert_eq!(github.hosts, "api.github.com and github.com");
    assert_eq!(github.used_by, ["git", "github"]);
    assert!(github.builtin && !github.saved);
    let origins = github_origins();
    for bad in ["", "has a space", "caf\u{e9}", &"x".repeat(9000)] {
        let e = app
            .set_declared_secret("github-token", bad, &origins)
            .await
            .unwrap_err();
        assert!(bad.is_empty() || !e.to_string().contains(bad), "{e}");
    }
    // Destinations the page did not show, and a name nothing declares, save nothing.
    for (name, shown) in [
        ("github-token", &origins[..1]),
        ("weather-key", &origins[..]),
    ] {
        let e = app
            .set_declared_secret(name, "test-key", shown)
            .await
            .unwrap_err();
        assert!(matches!(e, AppError::Invalid(_)), "{e:?}");
    }
    assert!(!app.declared_secrets().await.unwrap()[0].saved);
    within(
        "save",
        app.set_declared_secret("github-token", "test-key", &origins),
    )
    .await
    .unwrap();
    let github = app.declared_secrets().await.unwrap().remove(0);
    assert!(github.saved);
    assert_eq!(github.saved_note, None);
    let sealed = DataDir::open(dir.path().to_path_buf())
        .unwrap()
        .secrets_file();
    let bytes = std::fs::read(sealed).unwrap();
    assert!(!bytes.windows(8).any(|w| w == b"test-key"));
}

/// A process start (say the alarm recovering a kill) must not cancel the stored alarm or stop
/// the service before the boot settles: nothing is applied while the boot is held (the
/// waker's first pass, the `Starting` change and an alarm included); once the first resume
/// settles, its plan is applied.
#[tokio::test]
async fn unsettled_boot_applies_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let platform = RecordingPlatform::new();
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut cfg = AppConfig::new(test_config(dir.path(), NO_SERVER), platform.clone());
    cfg.debug_boot_gate = Some(gate.clone());
    let app = App::new(cfg);
    let starting = app.clone();
    let start = tokio::spawn(async move { starting.start(false).await });
    within("starting", async {
        while app.status() != AppStatus::Starting {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // The waker's first pass, the status change and an alarm all come and go meanwhile.
    app.alarm();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        plans(&platform),
        vec![],
        "a plan was applied during the held boot"
    );
    assert_eq!(app.last_plan(), None);
    // Task 9 (Task 8 review): meanwhile a backstop alarm ~HEARTBEAT_MS ahead stays armed, so a
    // crash during the boot is still recovered.
    let backstops = platform.backstops.lock().unwrap().clone();
    let now = now_ms();
    assert!(
        !backstops.is_empty(),
        "no backstop alarm during the held boot"
    );
    assert!(
        backstops
            .iter()
            .all(|at| (now + HEARTBEAT_MS - 5_000..=now + HEARTBEAT_MS).contains(at)),
        "{backstops:?} at {now}"
    );
    gate.notify_one();
    assert_eq!(within("start", start).await.unwrap(), AppStatus::Running);
    // Nothing due: once the first resume settles, the plan turns everything off.
    last_plan_becomes(&app, WakePlan::OFF).await;
    assert!(app.debug_resume_calls() >= 1);
    assert!(
        plans(&platform).iter().all(|p| *p == WakePlan::OFF),
        "{:?}",
        plans(&platform)
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn paused_start_does_not_boot() {
    let dir = tempfile::tempdir().unwrap();
    let (app, p) = app_with(test_config(dir.path(), NO_SERVER), Duration::from_secs(30));
    assert_eq!(within("start", app.start(true)).await, AppStatus::Paused);
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    drop(DataDir::open(dir.path().to_path_buf()).expect("no agent holds the dir"));
    // An alarm while paused resumes nothing, but applies the (off) plan again, so a service
    // the platform started for the alarm is stopped.
    tokio::time::sleep(Duration::from_millis(200)).await; // the waker's first pass
    let applied = plans(&p).len();
    app.alarm();
    assert_eq!(app.status(), AppStatus::Paused);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(app.debug_resume_calls(), 0);
    let after = plans(&p)[applied..].to_vec();
    assert!(
        !after.is_empty() && after.iter().all(|x| *x == WakePlan::OFF),
        "{after:?}"
    );
    assert_eq!(within("open", app.app_opened()).await, AppStatus::Running);
    assert!(app.boot_ms().is_some());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A first build that cannot run fails the start as `JsBuild`; the status is `Failed` and the
/// JS status says retryable; `retry_boot` re-enters the pipeline and the app comes up. A retry
/// while running changes nothing (it is not `app_opened`).
#[tokio::test]
async fn failed_js_build_retries_into_running() {
    use pidroid_core::jsbuild::test_support::{BaseConverter, MemoCompiler};
    use pidroid_core::jsbuild::JsStatus;
    let dir = tempfile::tempdir().unwrap();
    common::without_prefilled_cache(dir.path());
    let mut cfg = test_config(dir.path(), NO_SERVER);
    let converter = Arc::new(BaseConverter::failing_first(1));
    cfg.debug_js_pipeline = Some((converter.clone(), Arc::new(MemoCompiler)));
    let (app, _p) = app_with(cfg, Duration::from_secs(30));
    let status = within("start", app.start(false)).await;
    assert!(matches!(status, AppStatus::Failed(_)), "{status:?}");
    match app.js_status().get() {
        JsStatus::Failed { retryable, .. } => assert!(retryable),
        other => panic!("{other:?}"),
    }
    let status = within("retry", app.retry_boot()).await;
    assert_eq!(status, AppStatus::Running);
    assert_eq!(app.js_status().get(), JsStatus::Idle);
    assert_eq!(converter.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    // Not failed: a retry leaves the app alone (no reboot, no change).
    assert_eq!(within("again", app.retry_boot()).await, AppStatus::Running);
    assert_eq!(converter.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn opened_after_failure_boots() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(test_config(dir.path(), NO_SERVER), Duration::from_secs(30));
    let lock = DataDir::open(dir.path().to_path_buf()).unwrap();
    let status = within("start", app.start(false)).await;
    assert!(matches!(status, AppStatus::Failed(_)), "{status:?}");
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    drop(lock);
    assert_eq!(within("open", app.app_opened()).await, AppStatus::Running);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn turn_drives_plan() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![stalled_hello(Duration::from_millis(1500))],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (app, platform) = app_with(
        test_config(dir.path(), &server.origin()),
        Duration::from_secs(30),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let app2 = app.clone();
    let turn = tokio::spawn(async move { app2.submit("hello", "r1").await });
    // During the turn: the service runs and the heartbeat alarm is a minute out.
    within("active plan", async {
        loop {
            if let Some(p) = app.last_plan().filter(|p| p.service) {
                let now = now_ms();
                let at = p.alarm_at_ms.unwrap();
                assert!(
                    (now + 59_000..=now + 61_000).contains(&at),
                    "alarm {at} vs now {now}"
                );
                assert_eq!(p.wakelock_ms, Some(WAKELOCK_CAP_MS));
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let outcome = within("turn", turn).await.unwrap().unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    last_plan_becomes(&app, WakePlan::OFF).await;
    assert!(plans(&platform).iter().any(|p| p.service));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Runs a turn stalled 1.5 s on an app ticking every 200 ms; returns how many plans were
/// applied while it ran.
async fn stalled_turn(app: &Arc<App>, platform: &RecordingPlatform) -> usize {
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let before = plans(platform).len();
    let outcome = within("turn", app.submit("hello", "r1")).await.unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let during = plans(platform).len() - before;
    last_plan_becomes(app, WakePlan::OFF).await;
    during
}

async fn stalled_app(dir: &Path) -> (Arc<App>, Arc<RecordingPlatform>, ScriptedServer) {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![stalled_hello(Duration::from_millis(1500))],
    )])
    .await;
    let (app, platform) = app_with(
        test_config(dir, &server.origin()),
        Duration::from_millis(200),
    );
    (app, platform, server)
}

#[tokio::test]
async fn tick_reapplies_while_active() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, _server) = stalled_app(dir.path()).await;
    let during = stalled_turn(&app, &platform).await;
    assert!(during >= 4, "{during} plans applied during the turn");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn wakelock_reported_on_transitions() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, _server) = stalled_app(dir.path()).await;
    stalled_turn(&app, &platform).await;
    let reports = app
        .with_agent(async |a| a.reports(100).unwrap())
        .await
        .unwrap();
    let mut held: Vec<_> = reports
        .iter()
        .filter(|r| r["kind"] == "wakelock")
        .map(|r| {
            assert_eq!(r["capMs"], WAKELOCK_CAP_MS);
            r["held"].as_bool().unwrap()
        })
        .collect();
    held.reverse(); // oldest first
    assert_eq!(held, vec![true, false], "{reports:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn wake_is_single_flight() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WRITE), script(FIXTURE)],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(
        test_config(dir.path(), &server.origin()),
        Duration::from_secs(30),
    );
    // A UI attached: with none, the turn parked on its card would be closed at once (module doc
    // "Waiting on the user"), and this test is about the resumes.
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let outcome = within("submit", app.submit("write it", "r1"))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    // `start`'s own resume settles.
    let n = resume_calls_settled(&app).await;
    let gate = Arc::new(tokio::sync::Notify::new());
    let g = gate.clone();
    app.with_agent(async move |a| a.debug_hold_resume(Some(g)))
        .await
        .unwrap();
    app.alarm();
    app.alarm();
    assert_eq!(within("open", app.app_opened()).await, AppStatus::Running);
    gate.notify_one();
    within("resume", async {
        while app.debug_resume_calls() < n + 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // Nothing else was queued behind the held resume.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(app.debug_resume_calls(), n + 1);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The resume count once it has stayed the same for 300 ms.
async fn resume_calls_settled(app: &App) -> u32 {
    within("resumes settle", async {
        let mut last = app.debug_resume_calls();
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let now = app.debug_resume_calls();
            if now == last && now > 0 {
                return now;
            }
            last = now;
        }
    })
    .await
}

/// Starts an app (close timeout 1 s), holds a resume with the returned gate and times out a
/// shutdown behind it.
async fn shutdown_timed_out(dir: &Path, origin: &str) -> (Arc<App>, Arc<tokio::sync::Notify>) {
    let mut cfg = test_config(dir, origin);
    cfg.close_timeout = Duration::from_secs(1);
    let (app, _p) = app_with(cfg, Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let n = resume_calls_settled(&app).await;
    let gate = Arc::new(tokio::sync::Notify::new());
    let g = gate.clone();
    app.with_agent(async move |a| a.debug_hold_resume(Some(g)))
        .await
        .unwrap();
    app.alarm();
    within("held resume", async {
        while app.debug_resume_calls() < n + 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let res = tokio::time::timeout(Duration::from_secs(6), app.shutdown())
        .await
        .expect("shutdown returns within 6 s");
    assert!(
        matches!(res, Err(AppError::Agent(AgentError::CloseTimeout(_)))),
        "{res:?}"
    );
    (app, gate)
}

#[tokio::test]
async fn open_after_timed_out_shutdown_is_bounded() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(FIXTURE)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, gate) = shutdown_timed_out(dir.path(), &server.origin()).await;
    let n = app.debug_resume_calls();
    // The held call still blocks the close: each attempt gives up within the bound.
    let status = tokio::time::timeout(Duration::from_secs(6), app.app_opened())
        .await
        .expect("app_opened returns within 6 s");
    assert!(matches!(status, AppStatus::Failed(_)), "{status:?}");
    let res = tokio::time::timeout(
        Duration::from_secs(6),
        app.set_provider_key(
            &common::keyed_row().expect("a built-in ships").id,
            "test-key-2",
        ),
    )
    .await
    .expect("set_provider_key returns within 6 s");
    assert!(
        matches!(res, Err(AppError::Agent(AgentError::CloseTimeout(_)))),
        "{res:?}"
    );
    assert!(
        matches!(app.status(), AppStatus::Failed(_)),
        "{:?}",
        app.status()
    );
    app.alarm();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(app.debug_resume_calls(), n, "no resume while Failed");
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    gate.notify_one();
    assert_eq!(within("open", app.app_opened()).await, AppStatus::Running);
    // The refused key was not stored: the next turn still sends the old one.
    let outcome = within("turn", app.submit("hello", "r1")).await.unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let key = server.requests()[0]
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-api-key"))
        .map(|(_, v)| v.clone());
    assert_eq!(key.as_deref(), Some(TEST_KEY));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn shutdown_bounded_by_calls_in_flight() {
    let dir = tempfile::tempdir().unwrap();
    let (app, gate) = shutdown_timed_out(dir.path(), NO_SERVER).await;
    assert!(
        matches!(app.status(), AppStatus::Failed(_)),
        "{:?}",
        app.status()
    );
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    // Released, the resume finishes and a second shutdown closes the agent.
    gate.notify_one();
    within("shutdown", app.shutdown()).await.unwrap();
    DataDir::open(dir.path().to_path_buf()).expect("released by shutdown");
}

#[tokio::test]
async fn terminal_storage_fails_then_reopens() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(FIXTURE)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.storage_backoff = [
        Duration::from_millis(10),
        Duration::from_millis(20),
        Duration::from_millis(40),
    ];
    let (app, _p) = app_with(cfg, Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    resume_calls_settled(&app).await;
    app.with_agent(async |a| a.debug_fail_storage_commits_always(u32::MAX))
        .await
        .unwrap();
    let res = within("submit", app.submit("hello", "r1")).await;
    assert!(res.is_err(), "{res:?}");
    within("terminal", async {
        loop {
            let state = app.with_agent(async |a| a.state()).await.unwrap();
            if matches!(state, AgentState::Terminal(_)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    app.alarm();
    within("failed", async {
        while !matches!(app.status(), AppStatus::Failed(_)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    last_plan_becomes(&app, WakePlan::OFF).await;
    assert_eq!(within("open", app.app_opened()).await, AppStatus::Running);
    let state = app.with_agent(async |a| a.state()).await.unwrap();
    assert_eq!(state, AgentState::Running);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn set_key_starts_agent() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(FIXTURE)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(
        config_without_key(dir.path(), &server.origin()),
        Duration::from_secs(30),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let row = common::keyed_row().expect("a built-in ships");
    let status = within("set key", app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    assert_eq!(app.status(), AppStatus::Running);
    let status = within("replace key", app.set_provider_key(&row.id, "test-key-2"))
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    // No default is stored (C5): the first conversation starts on a pick.
    let pick = pidroid_core::models::AgentChoice {
        provider: row.id.clone(),
        model_id: common::row_models(&row.id).remove(0).id,
        thinking_level: "off".into(),
    };
    within("new", app.new_conversation(Some(pick)))
        .await
        .unwrap();
    let outcome = within("turn", app.submit("hello", "r1")).await.unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let reqs = server.requests();
    let key = reqs[0]
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-api-key"))
        .map(|(_, v)| v.clone());
    assert_eq!(key.as_deref(), Some("test-key-2"));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn shutdown_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.close_timeout = Duration::from_secs(1);
    let (app, _p) = app_with(cfg, Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app.with_agent(async |a| a.debug_call("agent", "debugHangClose", "[]").await)
        .await
        .unwrap()
        .unwrap();
    let res = tokio::time::timeout(Duration::from_secs(6), app.shutdown())
        .await
        .expect("shutdown returns within 6 s");
    assert!(
        matches!(res, Err(AppError::Agent(AgentError::CloseTimeout(_)))),
        "{res:?}"
    );
    let pending = app.pending_approvals().await;
    assert!(
        matches!(pending, Err(AppError::NotRunning(_))),
        "{pending:?}"
    );
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    DataDir::open(dir.path().to_path_buf()).expect("released by shutdown");
}

/// Task 9 (Task 8 review): a resume task that panics still clears `resuming` and `unsettled`,
/// so the boot settles (the plan applies) and later wakes resume again.
#[tokio::test]
async fn panicking_resume_settles_and_frees_the_flight() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(test_config(dir.path(), NO_SERVER), Duration::from_secs(30));
    app.debug_panic_next_resume();
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    // The first resume panicked; the boot settled anyway and the (off) plan applied.
    last_plan_becomes(&app, WakePlan::OFF).await;
    assert_eq!(app.debug_resume_calls(), 1);
    app.alarm();
    within("second resume", async {
        while app.debug_resume_calls() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Task 9: forgetting a tree revokes the capability's grants at or below its prefix (a folder
/// grant inside it and an exact path in it too), never those of a sibling sharing its name's
/// start.
#[tokio::test]
async fn revoke_prefix_covers_the_tree() {
    use pidroid_core::broker::capability::Mode;
    use pidroid_core::broker::path::{self, Match, Verb};
    use pidroid_core::broker::{GrantScope, GrantSpec};
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(test_config(dir.path(), NO_SERVER), Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let grant = |verb: Verb, vfs: &str, matching: Match| GrantSpec {
        matching,
        ..common::spec(
            verb,
            path::fs(vfs).unwrap(),
            Mode::Allow,
            GrantScope::Always,
        )
    };
    for spec in [
        grant(Verb::Read, "/shared/docs", Match::Prefix),
        grant(Verb::Read, "/shared/docs/sub", Match::Prefix),
        grant(Verb::Read, "/shared/docs/a.txt", Match::Exact),
        grant(Verb::Read, "/shared/docsx", Match::Prefix),
        grant(Verb::Write, "/shared/docs", Match::Prefix),
    ] {
        app.grant(spec).await.unwrap();
    }
    let docs = path::fs("/shared/docs").unwrap();
    assert_eq!(app.revoke_prefix(Verb::Read, &docs).await.unwrap(), 3);
    assert_eq!(app.revoke_prefix(Verb::Write, &docs).await.unwrap(), 1);
    let left = app
        .with_agent(async |a| a.grants().list().unwrap())
        .await
        .unwrap();
    let left: Vec<_> = left
        .iter()
        .filter(|g| g.path.as_str().starts_with("/fs/shared"))
        .map(|g| (g.path.as_str().to_string(), g.matching))
        .collect();
    assert_eq!(left, vec![("/fs/shared/docsx".to_string(), Match::Prefix)]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Task 9 fix rounds 1–2: Rust decides freshness. A name without its read grant (new, reused
/// after a forget, or registered by Kotlin but never granted after a crash) starts with only the
/// pick's read grant; a re-pick of a granted tree keeps every grant. Forgetting revokes read and
/// write at or below the tree.
#[tokio::test]
async fn shared_tree_grants_follow_registration() {
    use pidroid_core::broker::capability::Mode;
    use pidroid_core::broker::path::{self, Match, Verb};
    use pidroid_core::broker::{GrantScope, GrantSpec};
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(test_config(dir.path(), NO_SERVER), Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let spec = |verb: Verb, vfs: &str, matching: Match| GrantSpec {
        matching,
        ..common::spec(
            verb,
            path::fs(vfs).unwrap(),
            Mode::Allow,
            GrantScope::Always,
        )
    };
    let shared_grants = || async {
        let mut v: Vec<(Verb, String, Match)> = app
            .with_agent(async |a| a.grants().list().unwrap())
            .await
            .unwrap()
            .into_iter()
            .filter(|g| g.path.as_str().starts_with("/fs/shared"))
            .map(|g| (g.verb, g.path.as_str().to_string(), g.matching))
            .collect();
        v.sort_by_key(|(v, p, m)| format!("{v} {p} {m:?}"));
        v
    };
    // Left over from an earlier tree named `docs`.
    app.grant(spec(Verb::Write, "/shared/docs/sub", Match::Prefix))
        .await
        .unwrap();
    let read = (Verb::Read, "/fs/shared/docs".to_string(), Match::Prefix);
    app.add_shared_tree("docs").await.unwrap();
    assert_eq!(shared_grants().await, vec![read.clone()]);
    // A re-pick of the registered tree keeps what the user granted since.
    let write = (Verb::Write, "/fs/shared/docs".to_string(), Match::Prefix);
    app.grant(spec(Verb::Write, "/shared/docs", Match::Prefix))
        .await
        .unwrap();
    let id = app.add_shared_tree("docs").await.unwrap();
    let kept = shared_grants().await;
    assert!(kept.contains(&write), "{kept:?}");
    assert_eq!(kept.iter().filter(|g| **g == read).count(), 1, "{kept:?}");
    assert_eq!(app.add_shared_tree("docs").await.unwrap(), id);
    assert!(app.add_shared_tree("a/b").await.is_err());
    assert!(app.add_shared_tree("..").await.is_err());
    let held = shared_grants().await.len();
    assert_eq!(app.forget_shared_tree("docs").await.unwrap(), held);
    assert_eq!(shared_grants().await, vec![]);
    // Kotlin registered `docs` again, but the process died before Rust granted it; a write grant
    // inside it was left behind somehow. The next add finds no read grant, so it is fresh.
    app.grant(spec(Verb::Write, "/shared/docs/a.txt", Match::Exact))
        .await
        .unwrap();
    app.add_shared_tree("docs").await.unwrap();
    assert_eq!(shared_grants().await, vec![read]);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[test]
fn app_error_user_messages() {
    use pidroid_core::export::ExportError;
    assert_eq!(
        AppError::Export(ExportError::BadPassphrase).user_message(),
        "The passphrase is wrong."
    );
    assert_eq!(
        AppError::NotRunning(AppStatus::Paused).user_message(),
        "PiDroid is not running. Open it and try again."
    );
    let other = AppError::BadTreeName("a/b".into());
    assert_eq!(other.user_message(), other.to_string());
}

// --- Plan 2a Task 3: the background awake cap and bounded failed resumes ---

const T0: u64 = 1_795_000_000_000;
const MIN: u64 = 60_000;
const ACTIVE: WakeState = WakeState {
    active: true,
    at_ms: None,
    ..WakeState::IDLE
};

/// An app on a [`ManualClock`] at [`T0`], ticking every 50 ms, started (no model calls), whose
/// first resume has settled.
async fn manual_app(dir: &Path) -> (Arc<App>, Arc<RecordingPlatform>, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(T0));
    let mut cfg = test_config(dir, NO_SERVER);
    cfg.clock = clock.clone();
    let (app, platform) = app_with(cfg, Duration::from_millis(50));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    last_plan_becomes(&app, WakePlan::OFF).await;
    (app, platform, clock)
}

/// The awake plan (service, wakelock, heartbeat alarm) at clock time `now`.
fn awake_at(now: u64) -> WakePlan {
    WakePlan {
        service: true,
        wakelock_ms: Some(WAKELOCK_CAP_MS),
        alarm_at_ms: Some(now + HEARTBEAT_MS),
    }
}

/// Publishes an active wake, as the runtime's report of running work would.
async fn set_active(app: &App) {
    app.with_agent(async |a| a.debug_set_wake(ACTIVE))
        .await
        .unwrap();
}

async fn awake_notices(app: &App) -> usize {
    app.with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .iter()
        .filter(|n| n.kind == NoticeKind::AwakePaused)
        .count()
}

fn awake_paused(p: &RecordingPlatform) -> Vec<bool> {
    p.awake_paused.lock().unwrap().clone()
}

/// Moves `clock` to `T0 + at` and waits for the tick's plan.
async fn at(app: &App, clock: &ManualClock, at: u64, want: WakePlan) {
    clock.set_ms(T0 + at);
    last_plan_becomes(app, want).await;
}

/// The debug APK's shorter heartbeat (`AppConfig::heartbeat_ms`, set in its jni init): active
/// work arms the alarm that far ahead instead of [`HEARTBEAT_MS`]; `AppConfig::new` keeps the
/// release value.
#[tokio::test]
async fn config_heartbeat_sets_the_active_alarm() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(T0));
    let mut agent = test_config(dir.path(), NO_SERVER);
    agent.clock = clock.clone();
    let platform = RecordingPlatform::new();
    let cfg = AppConfig::new(agent, platform.clone());
    assert_eq!(cfg.heartbeat_ms, HEARTBEAT_MS);
    let app = App::new(AppConfig {
        tick: Duration::from_millis(50),
        heartbeat_ms: 10_000,
        ..cfg
    });
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    last_plan_becomes(&app, WakePlan::OFF).await;
    set_active(&app).await;
    let short = |now: u64| WakePlan {
        alarm_at_ms: Some(now + 10_000),
        ..awake_at(now)
    };
    last_plan_becomes(&app, short(T0)).await;
    // Each tick moves it on.
    at(&app, &clock, 4_000, short(T0 + 4_000)).await;
}

#[tokio::test]
async fn background_work_pauses_after_an_hour() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, clock) = manual_app(dir.path()).await;
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    at(&app, &clock, 59 * MIN, awake_at(T0 + 59 * MIN)).await;
    assert_eq!(awake_notices(&app).await, 0);
    at(&app, &clock, AWAKE_CAP_MS + 1_000, WakePlan::OFF).await;
    assert_eq!(awake_notices(&app).await, 1);
    assert_eq!(awake_paused(&platform), vec![true]);
    // A later tick or alarm does not resume while paused.
    app.alarm();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    // Opening the app clears the pause, its notice and its notification, and resumes.
    let calls = app.debug_resume_calls();
    assert_eq!(within("open", app.app_opened()).await, AppStatus::Running);
    assert_eq!(awake_paused(&platform), vec![true, false]);
    assert_eq!(awake_notices(&app).await, 0);
    within("resume after open", async {
        while app.debug_resume_calls() == calls {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn attached_ui_is_not_capped() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, clock) = manual_app(dir.path()).await;
    app.set_ui_visible(true);
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    for m in [30, 61, 90, 120] {
        at(&app, &clock, m * MIN, awake_at(T0 + m * MIN)).await;
    }
    assert_eq!(awake_notices(&app).await, 0);
    assert!(awake_paused(&platform).is_empty());
    // Leaving the app starts the window then, not when the work started.
    app.set_ui_visible(false);
    at(&app, &clock, 121 * MIN, awake_at(T0 + 121 * MIN)).await;
    at(&app, &clock, 180 * MIN, awake_at(T0 + 180 * MIN)).await;
    at(&app, &clock, 181 * MIN, WakePlan::OFF).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn keep_going_restarts_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, clock) = manual_app(dir.path()).await;
    // The resume Keep going starts waits here, so the work stays active meanwhile.
    let gate = Arc::new(tokio::sync::Notify::new());
    let g = gate.clone();
    app.with_agent(async |a| a.debug_hold_resume(Some(g)))
        .await
        .unwrap();
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    at(&app, &clock, AWAKE_CAP_MS, WakePlan::OFF).await;
    assert_eq!(awake_paused(&platform), vec![true]);
    clock.set_ms(T0 + 70 * MIN);
    within("keep going", app.keep_going()).await;
    assert_eq!(app.last_plan(), Some(awake_at(T0 + 70 * MIN)));
    assert_eq!(awake_paused(&platform), vec![true, false]);
    assert_eq!(awake_notices(&app).await, 0);
    // A new 60-minute window from Keep going.
    at(&app, &clock, 129 * MIN, awake_at(T0 + 129 * MIN)).await;
    at(&app, &clock, 130 * MIN, WakePlan::OFF).await;
    assert_eq!(awake_paused(&platform), vec![true, false, true]);
    // Keep going without a pause changes nothing.
    app.with_agent(async |a| a.debug_hold_resume(None))
        .await
        .unwrap();
    gate.notify_one();
    within("open", app.app_opened()).await;
    within("keep going", app.keep_going()).await;
    assert_eq!(awake_paused(&platform), vec![true, false, true, false]);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn failed_resumes_stop_renewing_the_wakelock() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p, _clock) = manual_app(dir.path()).await;
    app.set_ui_visible(true);
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    app.debug_fail_next_resumes(MAX_FAILED_RESUMES);
    for n in 1..=MAX_FAILED_RESUMES {
        let calls = app.debug_resume_calls();
        app.alarm();
        resume_settled_after(&app, calls).await;
        if n < MAX_FAILED_RESUMES {
            // The last wake (active) stays in place: the heartbeat resumes again.
            assert_eq!(app.last_plan(), Some(awake_at(T0)), "after failure {n}");
        }
    }
    let backoff = WakePlan {
        service: false,
        wakelock_ms: None,
        alarm_at_ms: Some(T0 + 3_600_000),
    };
    last_plan_becomes(&app, backoff).await;
    // A successful resume resets the count: the runtime's wake drives the plan again.
    let calls = app.debug_resume_calls();
    app.alarm();
    resume_settled_after(&app, calls).await;
    last_plan_becomes(&app, WakePlan::OFF).await;
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Waits until a resume started after `calls` resume calls has finished.
async fn resume_settled_after(app: &App, calls: u32) {
    within("resume", async {
        while app.debug_resume_calls() == calls {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    resume_calls_settled(app).await;
}

/// Preflight P16: the pause is in memory only; a new process (a new `App`) starts unpaused,
/// with a fresh window.
#[tokio::test]
async fn awake_pause_is_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p, clock) = manual_app(dir.path()).await;
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    at(&app, &clock, AWAKE_CAP_MS, WakePlan::OFF).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let (app, platform, _clock) = manual_app(dir.path()).await;
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    assert!(awake_paused(&platform).is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review #1: a poll loop of short sleeps (inactive, a sleep due within the grace window)
/// between active steps keeps the plan awake throughout, so it is capped like active work.
#[tokio::test]
async fn short_sleep_loop_still_pauses_after_an_hour() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, clock) = manual_app(dir.path()).await;
    let mut t = 0;
    while t < AWAKE_CAP_MS - MIN {
        clock.set_ms(T0 + t);
        let (wake, want) = if (t / MIN).is_multiple_of(2) {
            (ACTIVE, awake_at(T0 + t))
        } else {
            let at = T0 + t + 30_000;
            let wake = WakeState {
                active: false,
                at_ms: Some(at),
                ..WakeState::IDLE
            };
            let want = WakePlan {
                alarm_at_ms: Some(at),
                ..awake_at(T0)
            };
            (wake, want)
        };
        app.with_agent(async |a| a.debug_set_wake(wake))
            .await
            .unwrap();
        // This exact plan: the inactive wake (a sleep within the grace window) was applied.
        last_plan_becomes(&app, want).await;
        t += MIN;
    }
    assert!(awake_paused(&platform).is_empty());
    set_active(&app).await;
    at(&app, &clock, AWAKE_CAP_MS, WakePlan::OFF).await;
    assert_eq!(awake_paused(&platform), vec![true]);
    within("shutdown", app.shutdown()).await.unwrap();
}

fn error_500() -> Vec<Step> {
    vec![
        Step::Status(500),
        Step::Header("content-type", "application/json".into()),
        Step::Chunk(br#"{"type":"error","error":{"type":"api_error","message":"boom"}}"#.to_vec()),
        Step::End,
    ]
}

/// Review #2: the pause parks in-process work. A turn whose first model request failed sleeps
/// for Durable's retry backoff; while paused, the runtime's wake timer does not resume it and
/// no second request is sent. Keep going resumes it: the retry runs and the turn is answered.
#[tokio::test]
async fn pause_parks_sleeping_work_until_keep_going() {
    let server =
        ScriptedServer::start(vec![("/v1/messages", vec![error_500(), script(FIXTURE)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.retry_base_delay_ms = Some(1_500);
    let (app, platform) = app_with(cfg, Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let app2 = app.clone();
    let turn = tokio::spawn(async move { app2.submit("hello", "r1").await });
    within("first request", async {
        while server.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    app.debug_awake_pause().await;
    assert_eq!(awake_paused(&platform), vec![true]);
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    // Well past the backoff: nothing resumed the sleeping retry.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(
        server.requests().len(),
        1,
        "a request was sent while paused"
    );
    assert!(!turn.is_finished());
    within("keep going", app.keep_going()).await;
    let outcome = within("turn", turn).await.unwrap().unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(server.requests().len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review #4: a boot dismisses an `AwakePaused` notice an earlier process left (a new process
/// is never paused).
#[tokio::test]
async fn boot_dismisses_a_stale_awake_notice() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p, _clock) = manual_app(dir.path()).await;
    app.debug_awake_pause().await;
    assert_eq!(awake_notices(&app).await, 1);
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let (app, _p, _clock) = manual_app(dir.path()).await;
    assert_eq!(awake_notices(&app).await, 0);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review #5: failures while nothing keeps the process awake are not counted, and an app
/// open resets the count.
#[tokio::test]
async fn failed_resumes_count_only_awake_work_and_reset_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p, _clock) = manual_app(dir.path()).await;
    app.set_ui_visible(true);
    // Idle: three failures renew nothing, so none counts.
    app.debug_fail_next_resumes(MAX_FAILED_RESUMES);
    for _ in 0..MAX_FAILED_RESUMES {
        let calls = app.debug_resume_calls();
        app.alarm();
        resume_settled_after(&app, calls).await;
    }
    set_active(&app).await;
    last_plan_becomes(&app, awake_at(T0)).await;
    // Two awake failures, an open (whose resume also fails), then one more: still under the cap.
    app.debug_fail_next_resumes(MAX_FAILED_RESUMES - 1);
    for _ in 0..MAX_FAILED_RESUMES - 1 {
        let calls = app.debug_resume_calls();
        app.alarm();
        resume_settled_after(&app, calls).await;
    }
    app.debug_fail_next_resumes(1);
    let calls = app.debug_resume_calls();
    within("open", app.app_opened()).await;
    resume_settled_after(&app, calls).await;
    assert_eq!(app.last_plan(), Some(awake_at(T0)));
    within("shutdown", app.shutdown()).await.unwrap();
}

async fn runtime_paused(app: &App) -> bool {
    app.with_agent(async |a| a.debug_runtime_paused().await.unwrap())
        .await
        .unwrap()
}

/// Re-review A: a runtime rebuild that read the pause flag (true) races Keep going, whose
/// call to the old runtime is lost. The boot pushes the current flag once booted, so the new
/// runtime ends unpaused. And an app open always unpauses the runtime, even when Rust shows no
/// pause (a lost clearing call with no rebuild).
#[tokio::test]
async fn rebuild_racing_keep_going_leaves_the_runtime_unpaused() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _p, _clock) = manual_app(dir.path()).await;
    app.debug_awake_pause().await;
    assert!(runtime_paused(&app).await);
    // The rebuild reads `paused = true`, then waits at the gate.
    let gate = BootGate::default();
    let g = gate.clone();
    app.with_agent(async |a| a.debug_hold_boot(Some(g)))
        .await
        .unwrap();
    let app2 = app.clone();
    let poison = tokio::spawn(async move {
        app2.with_agent(async |a| a.debug_poison_runtime().await.map(|_| ()))
            .await
            .unwrap()
    });
    within("rebuild reads the flag", gate.reached.notified()).await;
    // Keep going stores `false`; its runtime call is lost to the restart.
    app.with_agent(async |a| a.debug_lose_next_set_paused())
        .await
        .unwrap();
    within("keep going", app.keep_going()).await;
    app.with_agent(async |a| a.debug_hold_boot(None))
        .await
        .unwrap();
    gate.release.notify_one();
    within("rebuild", poison).await.unwrap().unwrap();
    assert!(
        !runtime_paused(&app).await,
        "the rebuilt runtime stayed paused"
    );

    // (a) No rebuild: a lost clearing call leaves the runtime paused until an app open.
    app.debug_awake_pause().await;
    app.with_agent(async |a| a.debug_lose_next_set_paused())
        .await
        .unwrap();
    within("keep going", app.keep_going()).await;
    assert!(runtime_paused(&app).await);
    within("open", app.app_opened()).await;
    assert!(
        !runtime_paused(&app).await,
        "app open left the runtime paused"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Task 10: the providers API over frb ----

use pidroid_core::providers::custom::CustomProvider;
use pidroid_core::ui::api::UiError;

fn custom(name: &str, base_url: &str, key: bool) -> CustomProvider {
    CustomProvider {
        name: name.into(),
        base_url: base_url.into(),
        local_network: true,
        key,
        models: Vec::new(),
    }
}

async fn started(dir: &Path, origin: &str) -> Arc<App> {
    let (app, _p) = app_with(test_config(dir, origin), Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// The providers calls' refusals reach the UI with the codes and the Copy texts: a save
/// refusal is `invalid`, a failed fetch `failed`, a provider key's Secrets-page removal
/// `provider_key`.
#[tokio::test(flavor = "multi_thread")]
async fn ui_errors_map_codes() {
    let server = ScriptedServer::start(vec![(
        "/v1/models",
        vec![vec![Step::Status(500), Step::End]],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let app = started(dir.path(), NO_SERVER).await;
    let e = within(
        "bad name",
        app.save_custom_provider(custom("a b", "http://127.0.0.1:1/v1", false), None, None),
    )
    .await
    .unwrap_err();
    let e = UiError::from(e);
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("invalid", "Name must be 1–32 letters, digits, - or _")
    );

    let ok = CustomProvider {
        base_url: format!("{}/v1", server.origin()),
        ..custom("x", "", false)
    };
    within("save", app.save_custom_provider(ok, None, None))
        .await
        .unwrap();
    let e = UiError::from(
        within("fetch", app.fetch_provider_models("x"))
            .await
            .unwrap_err(),
    );
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("failed", "Could not fetch models: HTTP 500")
    );

    let row = common::keyed_row().expect("a built-in ships");
    within("key", app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    let e = UiError::from(
        app.remove_secret(&format!("provider-{}", row.id))
            .await
            .unwrap_err(),
    );
    assert_eq!(e.code, "provider_key");
    assert_eq!(
        e.message,
        format!(
            "This is the {} provider key; remove it in Settings → Providers",
            pidroid_core::providers::builtin(&row.id).unwrap().name
        )
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// `remove_provider_credential` takes a built-in's key away: its row reads `No key` again.
#[tokio::test(flavor = "multi_thread")]
async fn remove_provider_credential_over_api() {
    let dir = tempfile::tempdir().unwrap();
    let app = started(dir.path(), NO_SERVER).await;
    let row = common::keyed_row().expect("a built-in ships");
    let status = |app: Arc<App>, id: String| async move {
        app.providers()
            .await
            .unwrap()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .status
    };
    use pidroid_core::ui::api::types::UiProviderStatus;
    assert_eq!(
        status(app.clone(), row.id.clone()).await,
        UiProviderStatus::KeyStored
    );
    // Rust names the provider on its key's Secrets row.
    let secrets = app.secrets().await.unwrap();
    let name = pidroid_core::providers::builtin(&row.id).unwrap().name;
    assert!(
        secrets.iter().any(|s| s.provider.as_deref() == Some(name)),
        "{secrets:?}"
    );
    within("remove", app.remove_provider_credential(&row.id))
        .await
        .unwrap();
    assert_eq!(
        status(app.clone(), row.id.clone()).await,
        UiProviderStatus::NoKey
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// `add_provider_models` returns how many it added and the provider's `models` lists them.
#[tokio::test(flavor = "multi_thread")]
async fn add_provider_models_over_api() {
    let dir = tempfile::tempdir().unwrap();
    let app = started(dir.path(), NO_SERVER).await;
    within(
        "save",
        app.save_custom_provider(custom("x", "http://127.0.0.1:9/v1", false), None, None),
    )
    .await
    .unwrap();
    let added = within(
        "add",
        app.add_provider_models("x", vec!["m1".into(), "m2".into()]),
    )
    .await
    .unwrap();
    assert_eq!(added, 2);
    let x = app
        .providers()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == "custom-x")
        .unwrap();
    assert_eq!(
        x.models
            .unwrap()
            .iter()
            .map(|m: &pidroid_core::ui::api::types::UiCustomModel| m.id.as_str())
            .collect::<Vec<_>>(),
        ["m1", "m2"]
    );
    assert_eq!(x.model_count, 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A built-in row's `model_count` is its models in the running agent's list (the list
/// `App::models` shows); 0 while stopped.
#[tokio::test(flavor = "multi_thread")]
async fn builtin_model_count_follows_the_agent() {
    let dir = tempfile::tempdir().unwrap();
    let row = common::keyed_row().expect("a built-in ships");
    let count = |app: Arc<App>, id: String| async move {
        app.providers()
            .await
            .unwrap()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .model_count
    };
    {
        let (stopped, _p) = app_with(
            config_without_key(dir.path(), NO_SERVER),
            Duration::from_secs(30),
        );
        assert_eq!(count(stopped, row.id.clone()).await, 0);
    }
    let app = started(dir.path(), NO_SERVER).await;
    let want = within("models", app.models())
        .await
        .unwrap()
        .iter()
        .filter(|m| m.provider == row.id)
        .count();
    assert!(want > 0);
    assert_eq!(
        usize::try_from(count(app.clone(), row.id.clone()).await).unwrap(),
        want
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A wake with active work and a schedule's must-fire alarm at `alarm_at` (epoch ms).
fn active_with_alarm(alarm_at: u64) -> WakeState {
    WakeState {
        alarm_at_ms: Some(alarm_at),
        ..ACTIVE
    }
}

/// The awake cap's pause keeps only the schedule's alarm: no service, no wakelock.
#[tokio::test]
async fn awake_pause_keeps_the_schedule_alarm() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, clock) = manual_app(dir.path()).await;
    let alarm = T0 + 2 * AWAKE_CAP_MS;
    app.with_agent(async |a| a.debug_set_wake(active_with_alarm(alarm)))
        .await
        .unwrap();
    last_plan_becomes(&app, awake_at(T0)).await;
    let kept = WakePlan {
        service: false,
        wakelock_ms: None,
        alarm_at_ms: Some(alarm),
    };
    at(&app, &clock, AWAKE_CAP_MS, kept).await;
    assert_eq!(awake_paused(&platform), vec![true]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The schedule's alarm firing clears the pause as Keep going does: the work resumes and a new
/// window starts. An alarm that is not yet due leaves the pause alone.
#[tokio::test]
async fn pause_clears_when_the_schedule_alarm_fires() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, clock) = manual_app(dir.path()).await;
    let gate = Arc::new(tokio::sync::Notify::new());
    let g = gate.clone();
    app.with_agent(async |a| a.debug_hold_resume(Some(g)))
        .await
        .unwrap();
    let alarm = T0 + 2 * AWAKE_CAP_MS;
    app.with_agent(async |a| a.debug_set_wake(active_with_alarm(alarm)))
        .await
        .unwrap();
    last_plan_becomes(&app, awake_at(T0)).await;
    clock.set_ms(T0 + AWAKE_CAP_MS);
    last_plan_becomes(&app, capped(Some(alarm))).await;
    // Early (not due): nothing changes.
    app.alarm();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(awake_paused(&platform), vec![true]);
    clock.set_ms(alarm);
    app.alarm();
    last_plan_becomes(&app, awake_at(alarm)).await;
    assert_eq!(awake_paused(&platform), vec![true, false]);
    assert_eq!(awake_notices(&app).await, 0);
    gate.notify_one();
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A user Stop under the cap's pause cancels the schedule's alarm too, and the alarm firing
/// neither clears the pause nor resumes work. (A real Stop exists only as a process start with
/// `paused`, so the test sets the same flag on a running app.)
#[tokio::test]
async fn user_stop_still_cancels_the_schedule_alarm() {
    let dir = tempfile::tempdir().unwrap();
    let (app, platform, clock) = manual_app(dir.path()).await;
    let alarm = T0 + 2 * AWAKE_CAP_MS;
    app.with_agent(async |a| a.debug_set_wake(active_with_alarm(alarm)))
        .await
        .unwrap();
    last_plan_becomes(&app, awake_at(T0)).await;
    clock.set_ms(T0 + AWAKE_CAP_MS);
    last_plan_becomes(&app, capped(Some(alarm))).await;
    app.debug_user_stop().await;
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    clock.set_ms(alarm);
    let calls = app.debug_resume_calls();
    app.alarm();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(awake_paused(&platform), vec![true], "the pause was cleared");
    assert_eq!(app.debug_resume_calls(), calls, "work resumed");
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An install restored without its key: schedules still fall due. The reminder is delivered and the
/// agent run is refused once, without a model request, one notice tells the user (for a run that
/// reports, too) and the app settles. A failed chat of the user's own adds no notice.
#[tokio::test(flavor = "multi_thread")]
async fn schedules_with_no_provider() {
    let reminder = json!({"label": "Stretch", "message": "Stretch now", "after": "1m"});
    let run =
        json!({"label": "Check", "prompt": "check the tracker", "after": "1m", "report": true});
    let answers = [
        FIXTURE.to_owned(),
        common::tool_call_sse("schedule_create", &reminder),
        FIXTURE.to_owned(),
        common::tool_call_sse("schedule_create", &run),
        FIXTURE.to_owned(),
    ];
    let mut scripts: Vec<_> = answers.iter().map(|a| script(a)).collect();
    scripts.push(vec![Step::Status(400), Step::End]);
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _p) = app_with(
        test_config(dir.path(), &server.origin()),
        Duration::from_millis(100),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within("first", app.submit_text("remind me", vec![]))
        .await
        .unwrap();
    let conversation = app.selected_conversation().unwrap();
    let id = conversation.clone();
    app.with_agent(async move |a| {
        for path in [schedules(&id).unwrap(), schedule_runs(&id).unwrap()] {
            a.grants()
                .set(GrantSpec {
                    conversation: Some(id.clone()),
                    ..common::spec(Verb::Write, path, Mode::Allow, GrantScope::Conversation)
                })
                .unwrap();
        }
    })
    .await
    .unwrap();
    within("reminder", app.submit_text("remind me", vec![]))
        .await
        .unwrap();
    within("run", app.submit_text("check later", vec![]))
        .await
        .unwrap();
    within("failed chat", app.submit_text("fail", vec![]))
        .await
        .expect_err("the request is refused");
    assert_eq!(run_failed_notices(&app).await, vec![]);
    let provider = keyed_row().unwrap().id;
    within("remove", app.remove_provider_credential(&provider))
        .await
        .unwrap();
    // Archived, the schedules still run, and their entries leave it so.
    within(
        "archive",
        app.set_conversation_meta(&conversation, None, None, Some(true)),
    )
    .await
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    let asked = server.requests().len();

    let device = Arc::new(RecordingDevice::default());
    let mut cfg = config_without_key(dir.path(), &server.origin());
    cfg.device = Some(device.clone());
    let (app, _p) = app_with(cfg, Duration::from_millis(100));
    assert_eq!(
        within("restart", app.start(false)).await,
        AppStatus::Running
    );
    // Both fall due a minute after they were made: the reminder is delivered and the run fails.
    let mut feed = app.watch_conversation();
    // The failed chat's row is there from the start.
    let failed = |c: &UiConversation| c.items.iter().filter(|i| i.error.is_some()).count();
    tokio::time::timeout(Duration::from_secs(150), feed.wait_for(|c| failed(c) > 1))
        .await
        .expect("the scheduled run ends")
        .unwrap();
    last_plan_becomes(&app, WakePlan::OFF).await;
    let list = app.watch_conversations().borrow().clone();
    assert!(
        list.iter().any(|r| r.id == conversation && r.archived),
        "{list:?}"
    );
    let shown = feed.borrow().clone();
    assert_eq!(failed(&shown), 2);
    assert_eq!(
        shown.items.iter().rev().find_map(|i| i.error.as_deref()),
        Some("No model provider is set up, so this didn't run. Add one in Settings.")
    );
    assert!(shown.items.iter().any(|i| i.text.contains("Stretch now")));
    assert_eq!(
        server.requests().len(),
        asked,
        "no model request without a key"
    );
    let text = "Couldn't run: no model provider is set up. Add one in Settings, then retry.";
    assert_eq!(
        run_failed_notices(&app).await,
        vec![("Check".to_owned(), text.to_owned())]
    );
    let mut notified: Vec<(String, String)> = device
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(source, _, _)| source == "/device/notify")
        .map(|(_, _, args)| {
            let field = |k: &str| args[k].as_str().unwrap_or_default().to_owned();
            (field("title"), field("text"))
        })
        .collect();
    notified.sort();
    assert_eq!(
        notified,
        vec![
            ("Check".to_owned(), text.to_owned()),
            ("Stretch".to_owned(), "Stretch now".to_owned()),
        ]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The open `RunFailed` notices' titles and texts, as the Inbox shows them.
async fn run_failed_notices(app: &App) -> Vec<(String, String)> {
    let mut inbox = app.watch_inbox();
    within("inbox", async {
        // The Inbox follows the store: give it a moment to catch up.
        tokio::time::sleep(Duration::from_millis(300)).await;
    })
    .await;
    let shown = inbox.borrow_and_update().clone();
    shown
        .notices
        .iter()
        .filter(|n| n.kind == "RunFailed")
        .map(|n| (n.title.clone(), n.body.clone()))
        .collect()
}

/// Core work that holds the app awake runs the service and the wakelock with nothing for the agent
/// to do; the plan is off again when the last hold is dropped.
#[tokio::test]
async fn a_hold_keeps_an_idle_app_awake() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_without_key(dir.path(), NO_SERVER);
    let holds = cfg.awake.clone();
    let (app, _p) = app_with(cfg, Duration::from_secs(30));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    last_plan_becomes(&app, WakePlan::OFF).await;
    let first = holds.hold();
    let second = holds.hold();
    within("awake", async {
        while !app
            .last_plan()
            .is_some_and(|p| p.service && p.wakelock_ms.is_some())
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    drop(first);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(app.last_plan().unwrap().service);
    drop(second);
    last_plan_becomes(&app, WakePlan::OFF).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_user_stop_wins_over_a_hold() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_without_key(dir.path(), NO_SERVER);
    let holds = cfg.awake.clone();
    let (app, p) = app_with(cfg, Duration::from_secs(30));
    assert_eq!(within("start", app.start(true)).await, AppStatus::Paused);
    let _hold = holds.hold();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    assert!(plans(&p).iter().all(|x| *x == WakePlan::OFF));
}
