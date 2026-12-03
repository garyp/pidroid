//! The model and thinking level per conversation (UX batch Task 5): pi-ai's model list, Pi
//! Durable's `configure` (a change applies from the next request), and the stored default new
//! conversations start from (owner answer A1, a row of policy.db's `settings`).

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::policy::PolicyStore;
use pidroid_core::waker::RecordingPlatform;
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
/// The first listed conversation, created at first boot.
const FIRST: &str = "2";
const SONNET: &str = "claude-sonnet-5-5";
const HAIKU: &str = "claude-haiku-5-5";

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: Vec<Step>) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![first, script(HELLO)])]).await
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// The bodies of the model requests so far, oldest first.
fn bodies(server: &ScriptedServer) -> Vec<String> {
    server
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/messages")
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect()
}

fn invalid(r: Result<(), AppError>) -> String {
    match r {
        Err(AppError::Invalid(m)) => m,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn models_list_anthropic() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let models = within("models", app.models()).await.unwrap();
    let haiku = models.iter().find(|m| m.id == HAIKU).expect("haiku");
    assert_eq!(haiku.name, "Claude Haiku 5.5");
    assert_eq!(haiku.context_window, 1_000_000);
    assert_eq!(
        haiku.thinking_levels,
        ["off", "low", "medium", "high", "xhigh", "max"]
    );
    let sonnet = models.iter().find(|m| m.id == SONNET).expect("sonnet");
    assert_eq!(
        sonnet.thinking_levels,
        ["low", "medium", "high", "xhigh", "max"]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn configure_reaches_next_request() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within(
        "configure",
        app.configure_conversation(FIRST, SONNET, "high"),
    )
    .await
    .unwrap();
    let out = within("submit", app.submit_text("hi", vec![])).await;
    assert_eq!(out.unwrap(), SubmitOutcome::Answered);
    let b = bodies(&server);
    assert_eq!(b.len(), 1);
    assert!(b[0].contains(r#""model":"claude-sonnet-5-5""#), "{}", b[0]);
    assert!(b[0].contains(r#""effort":"high""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// App-test fix-ups Task 3: the configured level reaches the provider request. HAIKU is
/// `forceAdaptiveThinking` and `supportsMidConvoEffort` (pi-ai 1.7.0
/// `dist/providers/data/anthropic.json`), so a level is adaptive thinking with a per-request
/// effort marker (`dist/api/anthropic-messages.js` L1076–1089, L1349–1359), and `off` (no
/// `off: null` in its `thinkingLevelMap`) is `{"type":"disabled"}` (L1007, L1072–1075).
#[tokio::test]
async fn thinking_level_reaches_provider_request() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within(
        "configure",
        app.configure_conversation(FIRST, HAIKU, "medium"),
    )
    .await
    .unwrap();
    let out = within("submit", app.submit_text("hi", vec![])).await;
    assert_eq!(out.unwrap(), SubmitOutcome::Answered);
    within("configure", app.configure_conversation(FIRST, HAIKU, "off"))
        .await
        .unwrap();
    let out = within("submit", app.submit_text("again", vec![])).await;
    assert_eq!(out.unwrap(), SubmitOutcome::Answered);
    let b = bodies(&server);
    assert_eq!(b.len(), 2);
    assert!(b[0].contains(r#""model":"claude-haiku-5-5""#), "{}", b[0]);
    assert!(b[0].contains(r#""type":"adaptive""#), "{}", b[0]);
    assert!(b[0].contains(r#""display":"summarized""#), "{}", b[0]);
    assert!(b[0].contains(r#""effort":"medium""#), "{}", b[0]);
    assert!(
        b[1].contains(r#""thinking":{"type":"disabled"}"#),
        "{}",
        b[1]
    );
    assert!(!b[1].contains(r#""type":"adaptive""#), "{}", b[1]);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn configure_clamps_level() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let applied = app
        .with_agent(async |a| a.configure_conversation(FIRST, HAIKU, "minimal").await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(applied, (HAIKU.to_owned(), "low".to_owned()));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn configure_refuses_unknown() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    assert_eq!(
        invalid(
            app.configure_conversation(FIRST, "claude-nope", "low")
                .await
        ),
        "unknown model claude-nope"
    );
    assert_eq!(
        invalid(app.configure_conversation(FIRST, HAIKU, "huge").await),
        "unknown thinking level huge"
    );
    assert_eq!(
        invalid(app.configure_conversation("999", HAIKU, "low").await),
        "no such conversation"
    );
    // Malformed ids are refused before any runtime call.
    let bad = invalid(
        app.configure_conversation(FIRST, "claude nope", "low")
            .await,
    );
    assert!(bad.starts_with("unknown model"), "{bad}");
    let long = "a".repeat(65);
    let bad = invalid(app.configure_conversation(FIRST, &long, "low").await);
    assert!(bad.starts_with("unknown model"), "{bad}");
    assert!(app.configure_conversation("x", HAIKU, "low").await.is_err());
    // The default refuses the same.
    assert_eq!(
        invalid(app.set_default_agent("claude-nope", "low").await),
        "unknown model claude-nope"
    );
    assert_eq!(
        invalid(app.set_default_agent(HAIKU, "huge").await),
        "unknown thinking level huge"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 2: the model changes while a call waits on its approval.
#[tokio::test]
async fn configure_while_parked_applies_next_request() {
    let server = server(script(TOOL_WRITE)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let out = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Parked);
    within(
        "configure",
        app.configure_conversation(FIRST, SONNET, "high"),
    )
    .await
    .unwrap();
    let pending = app.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1);
    app.answer_approval(&pending[0].id.0, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("the request after the tool result", async {
        while bodies(&server).len() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let b = bodies(&server);
    assert!(b[0].contains(r#""model":"claude-haiku-5-5""#), "{}", b[0]);
    assert!(b[1].contains(r#""model":"claude-sonnet-5-5""#), "{}", b[1]);
    assert!(b[1].contains("toolu_1"), "after the tool result: {}", b[1]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Owner answer A1: a new conversation starts from the Settings default, not from the
/// conversation shown; the default outlives a restart.
#[tokio::test]
async fn new_conversation_uses_settings_default() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    assert_eq!(
        app.default_agent().await.unwrap(),
        (HAIKU.to_owned(), "off".to_owned(), true),
        "the built-in default"
    );
    within("default", app.set_default_agent(SONNET, "high"))
        .await
        .unwrap();
    within("configure", app.configure_conversation(FIRST, HAIKU, "low"))
        .await
        .unwrap();
    within("new", app.new_conversation()).await.unwrap();
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert!(b[0].contains(r#""model":"claude-sonnet-5-5""#), "{}", b[0]);
    assert!(b[0].contains(r#""effort":"high""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);

    let app = running(dir.path(), &server).await;
    assert_eq!(
        app.default_agent().await.unwrap(),
        (SONNET.to_owned(), "high".to_owned(), true)
    );
    within("new", app.new_conversation()).await.unwrap();
    within("submit", app.submit_text("again", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 2);
    assert!(b[1].contains(r#""model":"claude-sonnet-5-5""#), "{}", b[1]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The stored default is clamped as configure is, and a fresh data directory's first
/// conversation starts from it.
#[tokio::test]
async fn default_clamped_and_used_at_first_boot() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("default", app.set_default_agent(SONNET, "off"))
        .await
        .unwrap();
    assert_eq!(
        app.default_agent().await.unwrap(),
        (SONNET.to_owned(), "low".to_owned(), true)
    );
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    // The data directory without the harness database: the next boot creates the first
    // conversation from the stored default (BootConfig).
    for f in std::fs::read_dir(dir.path().join("db")).unwrap().flatten() {
        if f.file_name().to_string_lossy().starts_with("harness.db") {
            std::fs::remove_file(f.path()).unwrap();
        }
    }
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert!(b[0].contains(r#""model":"claude-sonnet-5-5""#), "{}", b[0]);
    assert!(b[0].contains(r#""effort":"low""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
}

fn unavailable<T: std::fmt::Debug>(r: Result<T, AppError>) -> (String, bool) {
    match r {
        Err(AppError::ModelUnavailable { model_id, default }) => (model_id, default),
        other => panic!("expected ModelUnavailable, got {other:?}"),
    }
}

/// Removes the harness database: the next boot finds no conversation listed.
fn drop_harness_db(dir: &Path) {
    for f in std::fs::read_dir(dir.join("db")).unwrap().flatten() {
        if f.file_name().to_string_lossy().starts_with("harness.db") {
            std::fs::remove_file(f.path()).unwrap();
        }
    }
}

/// A stored default naming a model pi-ai no longer lists (an app update can drop one): the app
/// starts, but no conversation is created on it, by boot or by `new_conversation`, until the
/// user picks another (owner: never fall back silently).
#[tokio::test]
async fn unavailable_default_needs_a_pick() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let policy = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    policy
        .execute_for_test(
            "INSERT INTO settings(key, value_json) VALUES \
             ('agent.default', '{\"modelId\":\"claude-gone\",\"thinkingLevel\":\"high\"}')",
        )
        .unwrap();
    drop(policy);
    // A fresh harness database: boot would create the first conversation.
    drop_harness_db(dir.path());

    let app = running(dir.path(), &server).await;
    assert_eq!(
        app.default_agent().await.unwrap(),
        ("claude-gone".to_owned(), "high".to_owned(), false)
    );
    assert!(
        app.watch_conversations().borrow().is_empty(),
        "boot created a conversation on an unavailable model"
    );
    assert_eq!(
        unavailable(app.new_conversation().await),
        ("claude-gone".to_owned(), true)
    );
    let ui = pidroid_core::ui::api::UiError::from(app.new_conversation().await.unwrap_err());
    assert_eq!(ui.code, "model_unavailable");
    assert_eq!(
        ui.message,
        "The default model is no longer available; choose another"
    );
    assert!(bodies(&server).is_empty());

    within("pick", app.set_default_agent(HAIKU, "off"))
        .await
        .unwrap();
    assert_eq!(
        app.default_agent().await.unwrap(),
        (HAIKU.to_owned(), "off".to_owned(), true)
    );
    within("new", app.new_conversation()).await.unwrap();
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 1);
    assert!(b[0].contains(r#""model":"claude-haiku-5-5""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A stored default row that cannot be read is no default at all: as for an unavailable model,
/// boot and `new_conversation` create nothing until the user picks one (owner: no silent
/// fallback to the built-in model; final review #6).
#[tokio::test]
async fn unreadable_default_needs_a_pick() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let policy = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    policy
        .execute_for_test(
            "INSERT INTO settings(key, value_json) VALUES ('agent.default', '{\"modelId\":1}')",
        )
        .unwrap();
    drop(policy);
    drop_harness_db(dir.path());

    let app = running(dir.path(), &server).await;
    assert!(!app.default_agent().await.unwrap().2);
    assert!(
        app.watch_conversations().borrow().is_empty(),
        "boot created a conversation without a readable default"
    );
    let ui = pidroid_core::ui::api::UiError::from(app.new_conversation().await.unwrap_err());
    assert_eq!(ui.code, "model_unavailable");
    assert_eq!(
        ui.message,
        "The default model is no longer available; choose another"
    );
    assert!(bodies(&server).is_empty());

    within("pick", app.set_default_agent(HAIKU, "off"))
        .await
        .unwrap();
    within("new", app.new_conversation()).await.unwrap();
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 1);
    assert!(b[0].contains(r#""model":"claude-haiku-5-5""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A conversation whose model pi-ai no longer lists refuses input before it is admitted, until
/// the user configures another.
#[tokio::test]
async fn unavailable_conversation_model_needs_a_pick() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    app.with_agent(async |a| {
        a.debug_call("agent", "debugConfigureModel", r#"["2","claude-gone"]"#)
            .await
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        unavailable(app.submit_text("hi", vec![]).await),
        ("claude-gone".to_owned(), false)
    );
    // Rust's text, shown outside the agent-content frame: no runtime-reported model id.
    let ui = pidroid_core::ui::api::UiError::from(app.submit_text("hi", vec![]).await.unwrap_err());
    assert_eq!(ui.code, "model_unavailable");
    assert_eq!(
        ui.message,
        "This conversation's model is no longer available; choose another"
    );
    assert!(bodies(&server).is_empty());
    let t = app
        .with_agent(async |a| a.transcript_of(Some(FIRST)).await)
        .await
        .unwrap()
        .unwrap();
    assert!(t.is_empty(), "the input was admitted: {t:?}");

    within("pick", app.configure_conversation(FIRST, SONNET, "high"))
        .await
        .unwrap();
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 1);
    assert!(b[0].contains(r#""model":"claude-sonnet-5-5""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
}
