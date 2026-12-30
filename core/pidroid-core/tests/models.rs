//! The model and thinking level per conversation (UX batch Task 5): pi-ai's model list, Pi
//! Durable's `configure` (a change applies from the next request), and the stored default new
//! conversations start from (owner answer A1, a row of policy.db's `settings`).

use crate::common;

use common::{script, within, Answers};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_default, keyed_row, other_row, row_models, test_config};
use pidroid_core::agent::{AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus, UnavailableReason};
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::models::AgentChoice;
use pidroid_core::policy::PolicyStore;
use pidroid_core::waker::RecordingPlatform;
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
/// The first listed conversation, created at first boot.
const FIRST: &str = "2";
const SONNET: &str = "claude-sonnet-5-5";
const HAIKU: &str = "claude-haiku-5-5";

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: Vec<Step>) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![first, script(HELLO)])]).await
}

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    started(test_config(dir, &server.origin())).await
}

async fn started(cfg: AgentConfig) -> Arc<App> {
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// The keyed built-in these tests run on (its mock answers the Anthropic fixtures).
fn p() -> String {
    keyed_row().expect("a keyed row ships").id
}

fn choice(model_id: &str, thinking_level: &str) -> AgentChoice {
    AgentChoice {
        provider: p(),
        model_id: model_id.into(),
        thinking_level: thinking_level.into(),
    }
}

/// Stores `value_json` as the default model row of the stopped app's data directory `dir`.
fn put_default(dir: &Path, value_json: &str) {
    let policy = PolicyStore::open(&dir.join("policy/policy.db")).unwrap();
    policy
        .execute_for_test(&format!(
            "INSERT INTO settings(key, value_json) VALUES ('agent.default', '{value_json}') \
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json"
        ))
        .unwrap();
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
        app.configure_conversation(FIRST, &p(), SONNET, "high"),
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
/// `forceAdaptiveThinking` and `supportsMidConvoEffort` (pi-ai 1.8.0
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
        app.configure_conversation(FIRST, &p(), HAIKU, "medium"),
    )
    .await
    .unwrap();
    let out = within("submit", app.submit_text("hi", vec![])).await;
    assert_eq!(out.unwrap(), SubmitOutcome::Answered);
    within(
        "configure",
        app.configure_conversation(FIRST, &p(), HAIKU, "off"),
    )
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
        .with_agent(async |a| {
            a.configure_conversation(FIRST, &p(), HAIKU, "minimal")
                .await
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(applied, choice(HAIKU, "low"));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn configure_refuses_unknown() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    assert_eq!(
        invalid(
            app.configure_conversation(FIRST, &p(), "claude-nope", "low")
                .await
        ),
        "unknown model claude-nope"
    );
    assert_eq!(
        invalid(app.configure_conversation(FIRST, &p(), HAIKU, "huge").await),
        "unknown thinking level huge"
    );
    assert_eq!(
        invalid(app.configure_conversation("999", &p(), HAIKU, "low").await),
        "no such conversation"
    );
    // Malformed ids are refused before any runtime call.
    let bad = invalid(
        app.configure_conversation(FIRST, &p(), "claude nope", "low")
            .await,
    );
    assert!(bad.starts_with("unknown model"), "{bad}");
    let long = "a".repeat(65);
    let bad = invalid(app.configure_conversation(FIRST, &p(), &long, "low").await);
    assert!(bad.starts_with("unknown model"), "{bad}");
    assert!(app
        .configure_conversation("x", &p(), HAIKU, "low")
        .await
        .is_err());
    // The default refuses the same.
    assert_eq!(
        invalid(app.set_default_agent(&p(), "claude-nope", "low").await),
        "unknown model claude-nope"
    );
    assert_eq!(
        invalid(app.set_default_agent(&p(), HAIKU, "huge").await),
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
        app.configure_conversation(FIRST, &p(), SONNET, "high"),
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
    // The first conversation runs on the interim default (plan 2g Task 3): the first model.
    let first = app.models().await.unwrap()[0].id.clone();
    assert!(b[0].contains(&format!(r#""model":"{first}""#)), "{}", b[0]);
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
    // The test config's stored default: the keyed row's first model at `off`.
    let first = row_models(&p()).remove(0).id;
    assert_eq!(
        app.default_agent().await.unwrap(),
        Some((choice(&first, "off"), true))
    );
    within("default", app.set_default_agent(&p(), SONNET, "high"))
        .await
        .unwrap();
    within(
        "configure",
        app.configure_conversation(FIRST, &p(), HAIKU, "low"),
    )
    .await
    .unwrap();
    within("new", app.new_conversation(None)).await.unwrap();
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
        Some((choice(SONNET, "high"), true))
    );
    within("new", app.new_conversation(None)).await.unwrap();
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
    within("default", app.set_default_agent(&p(), SONNET, "off"))
        .await
        .unwrap();
    assert_eq!(
        app.default_agent().await.unwrap(),
        Some((choice(SONNET, "low"), true))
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

fn unavailable<T: std::fmt::Debug>(r: Result<T, AppError>) -> (String, bool, UnavailableReason) {
    match r {
        Err(AppError::ModelUnavailable {
            model_id,
            default,
            reason,
        }) => (model_id, default, reason),
        other => panic!("expected ModelUnavailable, got {other:?}"),
    }
}

/// The UI's code and text of `r`'s error.
fn ui_error<T: std::fmt::Debug>(r: Result<T, AppError>) -> (String, String) {
    let ui = pidroid_core::ui::api::UiError::from(r.unwrap_err());
    (ui.code, ui.message)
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
    put_default(
        dir.path(),
        &format!(
            r#"{{"provider":"{}","modelId":"claude-gone","thinkingLevel":"high"}}"#,
            p()
        ),
    );
    // A fresh harness database: boot would create the first conversation.
    drop_harness_db(dir.path());

    let app = running(dir.path(), &server).await;
    assert_eq!(
        app.default_agent().await.unwrap(),
        Some((choice("claude-gone", "high"), false))
    );
    assert!(
        app.watch_conversations().borrow().is_empty(),
        "boot created a conversation on an unavailable model"
    );
    assert_eq!(
        unavailable(app.new_conversation(None).await),
        ("claude-gone".to_owned(), true, UnavailableReason::ModelGone)
    );
    let ui = pidroid_core::ui::api::UiError::from(app.new_conversation(None).await.unwrap_err());
    assert_eq!(ui.code, "model_unavailable");
    assert_eq!(
        ui.message,
        "The default model is no longer available; choose another"
    );
    assert!(bodies(&server).is_empty());

    within("pick", app.set_default_agent(&p(), HAIKU, "off"))
        .await
        .unwrap();
    assert_eq!(
        app.default_agent().await.unwrap(),
        Some((choice(HAIKU, "off"), true))
    );
    within("new", app.new_conversation(None)).await.unwrap();
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 1);
    assert!(b[0].contains(r#""model":"claude-haiku-5-5""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A stored default row that cannot be read (one without a provider among them) is no default
/// at all: boot and `new_conversation` create nothing until the user picks one (owner: no
/// silent fallback; final review #6; spec C5).
#[tokio::test]
async fn unreadable_default_needs_a_pick() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    put_default(
        dir.path(),
        r#"{"modelId":"claude-haiku-5-5","thinkingLevel":"off"}"#,
    );
    drop_harness_db(dir.path());

    let app = running(dir.path(), &server).await;
    assert_eq!(app.default_agent().await.unwrap(), None);
    assert!(
        app.watch_conversations().borrow().is_empty(),
        "boot created a conversation without a readable default"
    );
    assert_eq!(
        unavailable(app.new_conversation(None).await),
        (String::new(), true, UnavailableReason::NoDefault)
    );
    assert_eq!(
        ui_error(app.new_conversation(None).await),
        (
            "model_unavailable".to_owned(),
            "No default model yet. Choose a model for this conversation.".to_owned()
        )
    );
    assert!(bodies(&server).is_empty());

    within("pick", app.set_default_agent(&p(), HAIKU, "off"))
        .await
        .unwrap();
    within("new", app.new_conversation(None)).await.unwrap();
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 1);
    assert!(b[0].contains(r#""model":"claude-haiku-5-5""#), "{}", b[0]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The provider debug exports answer only a runtime booted with its debug tools (final review:
/// gate them with `debugToolsOn`); this one was not.
#[tokio::test]
async fn provider_debug_exports_need_debug_tools() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    for (export, args) in [
        ("debugCreateModelless", "[]"),
        ("debugBootConfig", "[]"),
        ("debugConfiguredModel", r#"["2"]"#),
        ("debugFailSetProviders", "[true]"),
    ] {
        let r = app
            .with_agent(async |a| a.debug_call("agent", export, args).await)
            .await
            .unwrap();
        let e = r.expect_err(export);
        assert!(format!("{e}").contains("debug only"), "{export}: {e}");
    }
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
        (
            "claude-gone".to_owned(),
            false,
            UnavailableReason::ModelGone
        )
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

    within(
        "pick",
        app.configure_conversation(FIRST, &p(), SONNET, "high"),
    )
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

/// Sets conversation `id`'s `pi.agent` model to `model_id` of `provider` unchecked (what a
/// buggy or hostile runtime could report).
async fn force_model(app: &App, id: &str, model_id: &str, provider: &str) {
    let args = serde_json::json!([id, model_id, provider]).to_string();
    app.with_agent(async |a| a.debug_call("agent", "debugConfigureModel", &args).await)
        .await
        .unwrap()
        .unwrap();
}

/// Review Focus 5 (spec "No silent fallback", C19): the conversation's provider comes from the
/// runtime and is untrusted. Rust refuses input with the reason the reported id leads to (check
/// 1: removed; check 2: no key; check 3, the runtime's: model gone), and the stored default the
/// same way; no request reaches the provider in any case.
#[tokio::test]
async fn runtime_provider_untrusted() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let model = row_models(&p()).remove(0).id;

    force_model(&app, FIRST, &model, "custom-ghost").await;
    assert_eq!(
        unavailable(app.submit_text("hi", vec![]).await),
        (model.clone(), false, UnavailableReason::ProviderRemoved)
    );
    assert_eq!(
        ui_error(app.submit_text("hi", vec![]).await),
        (
            "model_unavailable".to_owned(),
            "This conversation's provider was removed; choose another model".to_owned()
        )
    );

    if let Some(other) = other_row() {
        let other_model = row_models(&other.id).remove(0).id;
        force_model(&app, FIRST, &other_model, &other.id).await;
        assert_eq!(
            unavailable(app.submit_text("hi", vec![]).await),
            (other_model, false, UnavailableReason::NoKey)
        );
        assert_eq!(
            ui_error(app.submit_text("hi", vec![]).await).1,
            "This conversation's provider has no key. Add one in Settings → Providers, or choose \
             another model."
        );
    }

    force_model(&app, FIRST, "not-listed", &p()).await;
    assert_eq!(
        unavailable(app.submit_text("hi", vec![]).await),
        ("not-listed".to_owned(), false, UnavailableReason::ModelGone)
    );
    assert_eq!(
        ui_error(app.submit_text("hi", vec![]).await).1,
        "This conversation's model is no longer available; choose another"
    );
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);

    // The stored default on a provider that is gone.
    put_default(
        dir.path(),
        &format!(r#"{{"provider":"custom-ghost","modelId":"{model}","thinkingLevel":"off"}}"#),
    );
    let app = running(dir.path(), &server).await;
    assert_eq!(
        unavailable(app.new_conversation(None).await),
        (model.clone(), true, UnavailableReason::ProviderRemoved)
    );
    assert_eq!(
        ui_error(app.new_conversation(None).await).1,
        "The default model's provider was removed; choose another"
    );
    if let Some(other) = other_row() {
        let other_model = row_models(&other.id).remove(0).id;
        within("shutdown", app.shutdown()).await.unwrap();
        drop(app);
        put_default(
            dir.path(),
            &format!(
                r#"{{"provider":"{}","modelId":"{other_model}","thinkingLevel":"off"}}"#,
                other.id
            ),
        );
        let app = running(dir.path(), &server).await;
        assert_eq!(
            ui_error(app.new_conversation(None).await).1,
            "The default model's provider has no key. Add one in Settings → Providers, or choose \
             another model."
        );
        within("shutdown", app.shutdown()).await.unwrap();
    } else {
        within("shutdown", app.shutdown()).await.unwrap();
    }
    assert!(bodies(&server).is_empty(), "a request reached the provider");
}

/// C20: a default, or a conversation, on a provider whose sign-in expired is refused with the
/// sign-in-again reason, and nothing reaches the provider.
#[tokio::test]
async fn expired_default_reason() {
    use pidroid_core::datadir::DataDir;
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    // OpenAI's ChatGPT sign-in expired, as a refused refresh leaves it.
    let id = "openai";
    assert_ne!(p(), id, "the fixture's provider must stay usable");
    {
        let dd = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
        let secrets = pidroid_core::secrets::SecretStore::open(
            dd.secrets_file(),
            common::test_cipher(dir.path()),
            policy,
        );
        let b = pidroid_core::providers::builtin(id).unwrap();
        secrets
            .put_credential(
                pidroid_core::providers::oauth_binding(b, &pidroid_core::providers::oauth::CHATGPT),
                pidroid_core::secrets::Credential::Oauth(
                    pidroid_core::secrets::OAuthCredential::expired_shape("chatgpt", None),
                ),
            )
            .unwrap();
    }
    put_default(
        dir.path(),
        &format!(r#"{{"provider":"{id}","modelId":"gpt-test","thinkingLevel":"off"}}"#),
    );
    let app = running(dir.path(), &server).await;
    assert_eq!(
        unavailable(app.new_conversation(None).await),
        (
            "gpt-test".to_owned(),
            true,
            UnavailableReason::SignInExpired
        )
    );
    assert_eq!(
        ui_error(app.new_conversation(None).await).1,
        "The default model's provider needs you to sign in again."
    );
    force_model(&app, FIRST, "gpt-test", id).await;
    assert_eq!(
        unavailable(app.submit_text("hi", vec![]).await),
        (
            "gpt-test".to_owned(),
            false,
            UnavailableReason::SignInExpired
        )
    );
    assert_eq!(
        ui_error(app.submit_text("hi", vec![]).await).1,
        "This conversation's provider needs you to sign in again."
    );
    within("shutdown", app.shutdown()).await.unwrap();
    assert!(bodies(&server).is_empty(), "a request reached the provider");
}

/// Spec C5: with a key and no stored default nothing is guessed. `new_conversation(None)` is
/// refused with the no-default reason and creates nothing; a conversation started with an
/// explicit pick stores no default; once a default is set, `new_conversation(None)` uses it.
#[tokio::test]
async fn no_default_requires_pick() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = started(config_without_default(dir.path(), &server.origin())).await;
    assert_eq!(app.default_agent().await.unwrap(), None);
    assert!(
        app.watch_conversations().borrow().is_empty(),
        "boot created a conversation without a default"
    );
    assert_eq!(
        unavailable(app.new_conversation(None).await),
        (String::new(), true, UnavailableReason::NoDefault)
    );
    assert_eq!(
        ui_error(app.new_conversation(None).await),
        (
            "model_unavailable".to_owned(),
            "No default model yet. Choose a model for this conversation.".to_owned()
        )
    );
    assert!(
        app.watch_conversations().borrow().is_empty(),
        "nothing is created"
    );

    let id = within("new", app.new_conversation(Some(choice(HAIKU, "off"))))
        .await
        .unwrap();
    assert_eq!(
        app.default_agent().await.unwrap(),
        None,
        "a pick stores no default"
    );
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 1);
    assert!(b[0].contains(r#""model":"claude-haiku-5-5""#), "{}", b[0]);

    within("default", app.set_default_agent(&p(), SONNET, "high"))
        .await
        .unwrap();
    let next = within("new", app.new_conversation(None)).await.unwrap();
    assert_ne!(next, id);
    within("submit", app.submit_text("again", vec![]))
        .await
        .unwrap();
    let b = bodies(&server);
    assert_eq!(b.len(), 2);
    assert!(b[1].contains(r#""model":"claude-sonnet-5-5""#), "{}", b[1]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An A2UI v1.0 action from surface `form` of conversation `conversation`.
fn ui_action(conversation: &str) -> pidroid_core::ui::api::types::UiRendererMessage {
    let action = serde_json::json!({"version": "1.0", "action": {
        "name": "save", "surfaceId": "form", "sourceComponentId": "saveButton",
        "timestamp": "2026-11-28T10:00:00.000Z", "context": {}
    }});
    pidroid_core::ui::api::types::UiRendererMessage {
        surface_key: "form".into(),
        conversation_id: Some(conversation.into()),
        message_json: action.to_string(),
        render_id: None,
    }
}

/// Review fix 4: checks 0–2 guard every way input is admitted, not only the composer. A retry
/// and a surface action are refused for a conversation with no model (check 0), on a removed
/// provider (check 1) and on one without a key (check 2); no request reaches the provider. Fix
/// 3: a model id the runtime reports that fails the id rule is not carried in the refusal.
#[tokio::test]
async fn admission_checks_cover_retry_and_ui_messages() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    // `debugCreateModelless` (check 0) answers only a runtime booted with its debug tools.
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_tools = true;
    let app = started(cfg).await;
    let model = row_models(&p()).remove(0).id;

    // Check 1: a removed provider.
    force_model(&app, FIRST, &model, "custom-ghost").await;
    assert_eq!(
        unavailable(app.retry_conversation(FIRST).await),
        (model.clone(), false, UnavailableReason::ProviderRemoved)
    );
    assert_eq!(
        unavailable(app.submit_ui_message(ui_action(FIRST)).await),
        (model.clone(), false, UnavailableReason::ProviderRemoved)
    );

    // Check 2: a provider without a key.
    if let Some(other) = other_row() {
        let other_model = row_models(&other.id).remove(0).id;
        force_model(&app, FIRST, &other_model, &other.id).await;
        assert_eq!(
            unavailable(app.retry_conversation(FIRST).await),
            (other_model.clone(), false, UnavailableReason::NoKey)
        );
        assert_eq!(
            unavailable(app.submit_ui_message(ui_action(FIRST)).await),
            (other_model, false, UnavailableReason::NoKey)
        );
    }

    // Fix 3: a card-unsafe id from the runtime is dropped from the refusal.
    force_model(&app, FIRST, "bad id\u{202E}", "custom-ghost").await;
    assert_eq!(
        unavailable(app.submit_text("hi", vec![]).await),
        (String::new(), false, UnavailableReason::ProviderRemoved)
    );
    assert_eq!(
        unavailable(app.retry_conversation(FIRST).await),
        (String::new(), false, UnavailableReason::ProviderRemoved)
    );

    // Check 0: a listed conversation with no model.
    let out = app
        .with_agent(async |a| a.debug_call("agent", "debugCreateModelless", "[]").await)
        .await
        .unwrap()
        .unwrap();
    let bare: String = serde_json::from_str(&out).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !app
        .watch_conversations()
        .borrow()
        .iter()
        .any(|c| c.id == bare)
    {
        assert!(std::time::Instant::now() < deadline, "{bare} never listed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        unavailable(app.retry_conversation(&bare).await),
        (String::new(), false, UnavailableReason::NoDefault)
    );
    assert_eq!(
        unavailable(app.submit_ui_message(ui_action(&bare)).await),
        (String::new(), false, UnavailableReason::NoDefault)
    );
    assert_eq!(
        ui_error(app.retry_conversation(&bare).await),
        (
            "model_unavailable".to_owned(),
            "No default model yet. Choose a model for this conversation.".to_owned()
        )
    );

    assert!(bodies(&server).is_empty(), "a request reached the provider");
    within("shutdown", app.shutdown()).await.unwrap();
}
