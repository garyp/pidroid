//! Plan 2g Task 8: the runtime with several providers (spec "Boot, runtime and the conversation's
//! provider", "AppStatus and boot gate", C4, C10, C16, C19, C21). Every shipped built-in and every
//! saved custom provider is registered at boot; a key or provider change reaches the running
//! runtime through `setProviders` with no restart; the core boots once any provider is usable.
//!
//! Rows are data (C21): the keyed built-in is [`common::keyed_row`], the second one
//! [`common::other_row`], each answered by a loopback mock in its own API's wire format
//! ([`common::chat_path`], [`common::text_sse`]); custom providers are OpenAI-compatible servers
//! at a loopback mock's `/v1`. No test uses a real key.

use crate::common;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use common::{
    chat_path, chat_rows, config_without_default, config_without_key, key_only_rows, keyed_row,
    other_row, row_models, script, shared_rows, test_config, text_sse, tool_call_sse, within, Row,
    TEST_KEY, TEXT_ANSWER,
};
use pidroid_core::agent::{store_provider_key, Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus, UnavailableReason};
use pidroid_core::egress::AuthSlot;
use pidroid_core::models::AgentChoice;
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::custom::{CustomModel, CustomProvider};
use pidroid_core::providers::{builtin, builtin_binding};
use pidroid_core::secrets::ApiPreset;
use pidroid_core::ui::api::UiError;
use pidroid_core::ui::export_md::EXPORT_STAGING_DIR;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{Recorded, ScriptedServer, Step};
use zeroize::Zeroizing;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// The first listed conversation, created at first boot on the stored default.
const FIRST: &str = "2";

// ---- helpers ----

/// Every log record of this test process, so a test can check none holds the key.
static LOGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CAPTURE: Capture = Capture;
static INSTALLED: OnceLock<()> = OnceLock::new();

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        LOGS.lock()
            .unwrap()
            .push(format!("{} {}", r.target(), r.args()));
    }
    fn flush(&self) {}
}

/// Installs the capturing logger (once per process).
fn capture_logs() {
    INSTALLED.get_or_init(|| {
        log::set_logger(&CAPTURE).expect("one logger");
        log::set_max_level(log::LevelFilter::Trace);
    });
}

fn app_of(cfg: AgentConfig) -> Arc<App> {
    App::new(AppConfig::new(cfg, RecordingPlatform::new()))
}

/// A custom provider `name` at `base_url` (on the local network), taking a key or not, with
/// models `ids` (the last, `vision`, if listed, takes images).
fn custom(name: &str, base_url: &str, key: bool, ids: &[&str]) -> CustomProvider {
    CustomProvider {
        name: name.into(),
        base_url: base_url.into(),
        local_network: true,
        key,
        models: ids
            .iter()
            .map(|id| CustomModel {
                id: (*id).into(),
                name: None,
                context_window: None,
                input: (*id == "vision").then(|| vec!["text".into(), "image".into()]),
            })
            .collect(),
    }
}

fn pick(provider: &str, model_id: &str) -> AgentChoice {
    AgentChoice {
        provider: provider.into(),
        model_id: model_id.into(),
        thinking_level: "off".into(),
    }
}

/// An OpenAI-compatible server: every `POST /v1/chat/completions` answers the text fixture.
async fn openai_server() -> ScriptedServer {
    ScriptedServer::start(vec![(
        "/v1/chat/completions",
        vec![script(text_sse("openai-completions"))],
    )])
    .await
}

/// A server answering `row`'s first model in its wire format, every request.
async fn row_server(row: &Row) -> ScriptedServer {
    let m = row_models(&row.id).remove(0);
    ScriptedServer::start(vec![(
        Box::leak(chat_path(&m).into_boxed_str()) as &str,
        vec![script(text_sse(&m.api))],
    )])
    .await
}

/// `cfg` with `row`'s origin rewritten to `server` instead.
fn rewrite(cfg: &mut AgentConfig, row: &Row, server: &ScriptedServer) {
    for (from, to) in &mut cfg.origin_rewrites {
        if *from == row.origin {
            *to = server.origin();
        }
    }
}

/// Whether the shown or given conversation's transcript has the answer text.
async fn answered(app: &App, conv: &str, text: &str) -> bool {
    app.with_agent(async |a| a.transcript_of(Some(conv)).await)
        .await
        .unwrap()
        .unwrap()
        .iter()
        .any(|(role, t)| role == "assistant" && t.contains(text))
}

/// A new conversation on `choice`, shown, answered once against its mock.
async fn chat(app: &App, choice: AgentChoice, text: &str) -> String {
    let conv = within("new", app.new_conversation(Some(choice)))
        .await
        .unwrap();
    let out = within("submit", app.submit_text("say it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert!(answered(app, &conv, text).await, "no answer in {conv}");
    conv
}

/// The requests `server` saw carrying the key in one of built-in `row`'s header slots.
fn keyed_requests(server: &ScriptedServer, row: &Row) -> usize {
    let slots = builtin(&row.id).and_then(builtin_binding).unwrap().auths;
    server
        .requests()
        .iter()
        .filter(|r| {
            slots.iter().any(|s| {
                r.headers
                    .contains(&(s.header.clone(), format!("{}{TEST_KEY}", s.prefix)))
            })
        })
        .count()
}

fn unavailable<T: std::fmt::Debug>(r: Result<T, AppError>) -> (String, UnavailableReason) {
    match r {
        Err(AppError::ModelUnavailable {
            model_id, reason, ..
        }) => (model_id, reason),
        other => panic!("expected ModelUnavailable, got {other:?}"),
    }
}

/// A JSON value from a debug call's boundary-encoded result.
async fn debug(app: &App, export: &str, args: Value) -> Value {
    let out = app
        .with_agent(async |a| a.debug_call("agent", export, &args.to_string()).await)
        .await
        .unwrap()
        .unwrap_or_else(|e| panic!("{export}: {e}"));
    serde_json::from_str(&out).unwrap()
}

// ---- boot gate ----

/// Decision 8 (refining Task 3's gate): no provider → `missing_key`; a saved keyless custom
/// provider without models is not usable, so the core still does not boot; its first model
/// makes it usable, and the save boots the stopped core, which then answers on it.
#[tokio::test(flavor = "multi_thread")]
async fn boot_gate() {
    let server = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(config_without_key(dir.path(), &server.origin()));
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let base = format!("{}/v1", server.origin());
    let status = within(
        "save",
        app.save_custom_provider(custom("lan", &base, false, &[]), None, None),
    )
    .await
    .unwrap();
    assert_eq!(status, AppStatus::MissingKey);
    assert_eq!(app.status(), AppStatus::MissingKey);
    let status = within(
        "save with a model",
        app.save_custom_provider(
            custom("lan", &base, false, &["m1"]),
            Some("lan".into()),
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(status, AppStatus::Running);
    chat(&app, pick("custom-lan", "m1"), TEXT_ANSWER).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A key stored for an extension provider (here the built-in Tinfoil's) is a usable provider: with
/// only that key stored the stopped app boots, though no built-in or custom provider has one.
#[tokio::test(flavor = "multi_thread")]
async fn extension_provider_key_boots() {
    let server = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(config_without_key(dir.path(), &server.origin()));
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let status = within("key", app.set_provider_key("ext-tinfoil", TEST_KEY))
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Refreshing an extension provider's models needs the running agent and a provider the
/// extensions declare: stopped is `NotRunning`, an unknown id is `Invalid`.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_provider_models_checks_state_and_id() {
    let server = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(config_without_key(dir.path(), &server.origin()));
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let stopped = within("refresh", app.refresh_provider_models("ext-tinfoil")).await;
    assert!(
        matches!(stopped, Err(AppError::NotRunning(_))),
        "{stopped:?}"
    );
    within("key", app.set_provider_key("ext-tinfoil", TEST_KEY))
        .await
        .unwrap();
    // Tinfoil's model list is fetched, so Settings offers the refresh; a built-in's catalog is fixed.
    let rows = within("providers", app.providers()).await.unwrap();
    let can = |id: &str| rows.iter().find(|p| p.id == id).unwrap().can_refresh_models;
    assert!(can("ext-tinfoil"));
    assert!(!rows
        .iter()
        .any(|p| p.kind == "builtin" && p.can_refresh_models));
    let unknown = within("refresh", app.refresh_provider_models("ext-nope")).await;
    assert!(matches!(unknown, Err(AppError::Invalid(_))), "{unknown:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// C21, Decision 8 (moved from Task 4, preflight P6): no provider is required. With only one
/// chat row's key stored (each row in turn, a fresh data directory each), the agent boots and
/// a turn reaches that row's mock with the key in one of the row's header slots; with no key
/// stored it does not start.
#[tokio::test]
async fn first_key_of_any_row_boots() {
    for row in chat_rows() {
        let b = builtin(&row.id).expect("a shipped row");
        let slots = builtin_binding(b).expect("a keyed row").auths;
        // Any path: the mock answers 404 for paths it has no script for, after recording them.
        let server = ScriptedServer::start(vec![]).await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_without_key(dir.path(), &server.origin());
        cfg.retry_base_delay_ms = Some(1);
        let res = Agent::start(cfg.clone()).await;
        assert!(
            matches!(res, Err(AgentError::MissingSecret)),
            "{}: {:?}",
            row.id,
            res.err()
        );
        store_provider_key(dir.path(), cfg.cipher.clone(), &row.id, TEST_KEY).unwrap();
        let agent = within("start", Agent::start(cfg))
            .await
            .unwrap_or_else(|e| {
                panic!("{}: {e}", row.id);
            });
        // No default is stored (C5): the conversation starts on a pick of the row's first model.
        let choice = pick(&row.id, &row_models(&row.id).remove(0).id);
        let conv = within("new", agent.create_conversation(Some(&choice)))
            .await
            .unwrap_or_else(|e| panic!("{}: {e}", row.id));
        // The mock's 404 fails the turn; only its request matters here.
        let _ = within("submit", agent.submit("hello", "r1", Some(&conv))).await;
        within("close", agent.close()).await.unwrap();
        let reqs = server.requests();
        assert!(!reqs.is_empty(), "{}: no request reached the mock", row.id);
        for r in &reqs {
            let keyed = slots.iter().any(|s| {
                r.headers
                    .contains(&(s.header.clone(), format!("{}{TEST_KEY}", s.prefix)))
            });
            assert!(keyed, "{}: no key in a slot: {:?}", row.id, r.headers);
            assert!(
                !format!("{:?}", r.headers).contains("pidroid-secret:"),
                "{}: a placeholder was sent",
                row.id
            );
        }
    }
}

// ---- neutrality ----

/// Every trusted string the app shows for the running core: the status name, each provider's
/// status text, the picker's provider names, the shown conversation's provider name, and the
/// texts of the refusals a user can meet without a default.
async fn shown_strings(app: &App) -> Vec<String> {
    let mut out = vec![app.status().name().to_owned()];
    for p in app.providers().await.unwrap() {
        out.push(p.status_text);
    }
    for m in app.models().await.unwrap() {
        out.push(m.provider_name);
    }
    if let Some(a) = &app.watch_live().borrow().agent {
        out.push(a.provider_name.clone());
    }
    for e in [
        app.new_conversation(None).await.err(),
        app.retry_conversation("999").await.err(),
    ]
    .into_iter()
    .flatten()
    {
        out.push(UiError::from(e).message);
    }
    out
}

fn assert_neutral(what: &str, strings: &[String]) {
    for s in strings {
        assert!(
            !s.to_lowercase().contains("anthropic"),
            "{what}: a shown string names a provider: {s:?}"
        );
    }
}

/// C21: a data directory with only a custom provider, and one with only a built-in row other than
/// `anthropic` (the first such row), each boots, answers a turn against its mock, and no status,
/// error or picker string it shows names `anthropic`.
#[tokio::test(flavor = "multi_thread")]
async fn provider_neutrality() {
    // Only a custom provider.
    let server = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(config_without_key(dir.path(), &server.origin()));
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let missing = vec![
        app.status().name().to_owned(),
        UiError::from(app.models().await.unwrap_err()).message,
    ];
    assert_neutral("no provider", &missing);
    let base = format!("{}/v1", server.origin());
    within(
        "save",
        app.save_custom_provider(custom("lan", &base, false, &["m1"]), None, None),
    )
    .await
    .unwrap();
    assert_eq!(app.status(), AppStatus::Running);
    chat(&app, pick("custom-lan", "m1"), TEXT_ANSWER).await;
    assert_neutral("custom only", &shown_strings(&app).await);
    within("shutdown", app.shutdown()).await.unwrap();

    // Only a built-in other than anthropic.
    let Some(row) = chat_rows().into_iter().find(|r| r.id != "anthropic") else {
        return;
    };
    let server = row_server(&row).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(config_without_key(dir.path(), &server.origin()));
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let status = within("key", app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    let model = row_models(&row.id).remove(0).id;
    chat(&app, pick(&row.id, &model), TEXT_ANSWER).await;
    assert_eq!(keyed_requests(&server, &row), 1, "{}", row.id);
    assert_neutral(&row.id, &shown_strings(&app).await);
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- keys ----

/// Keys never reach JS: after `set_provider_key` (at boot and live) and a keyed custom provider's
/// save, no UI result, no boot config or provider list the runtime received, no runtime call's
/// result and no log record holds the key.
#[tokio::test(flavor = "multi_thread")]
async fn keys_never_reach_js() {
    capture_logs();
    let keyed = keyed_row().expect("a keyed row ships");
    let server = row_server(&keyed).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config_without_key(dir.path(), &server.origin());
    cfg.debug_tools = true;
    let app = app_of(cfg);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    assert_eq!(
        within("key", app.set_provider_key(&keyed.id, TEST_KEY))
            .await
            .unwrap(),
        AppStatus::Running
    );
    if let Some(other) = other_row() {
        within("live key", app.set_provider_key(&other.id, TEST_KEY))
            .await
            .unwrap();
    }
    let base = format!("{}/v1", server.origin());
    within(
        "custom",
        app.save_custom_provider(
            custom("k", &base, true, &["m1"]),
            None,
            Some(Zeroizing::new(TEST_KEY.to_owned())),
        ),
    )
    .await
    .unwrap();
    let model = row_models(&keyed.id).remove(0).id;
    let conv = chat(&app, pick(&keyed.id, &model), TEXT_ANSWER).await;

    let mut seen = vec![
        format!("{:?}", app.status()),
        format!("{:?}", app.providers().await.unwrap()),
        format!("{:?}", app.models().await.unwrap()),
        format!("{:?}", app.secrets().await.unwrap()),
        format!("{:?}", app.activity(1000).await.unwrap()),
        format!("{:?}", app.grants().await.unwrap()),
        format!("{:?}", app.default_agent().await.unwrap()),
        format!("{:?}", app.watch_live().borrow()),
        format!("{:?}", app.watch_conversation().borrow()),
    ];
    let boot = debug(&app, "debugBootConfig", json!([])).await;
    assert!(boot["boot"].is_string(), "{boot}");
    // The keyed providers reached the runtime with their placeholders.
    let providers: Value = serde_json::from_str(boot["providers"].as_str().unwrap()).unwrap();
    let placeholder = |id: &str| {
        providers
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .map(|p| p["placeholder"].clone())
    };
    assert_eq!(
        placeholder(&keyed.id),
        Some(json!(format!("pidroid-secret:provider-{}", keyed.id)))
    );
    assert_eq!(
        placeholder("custom-k"),
        Some(json!("pidroid-secret:provider-custom-k"))
    );
    seen.push(boot.to_string());
    seen.push(debug(&app, "models", json!([])).await.to_string());
    seen.push(
        debug(&app, "conversationAgent", json!([conv]))
            .await
            .to_string(),
    );
    seen.push(debug(&app, "transcript", json!([])).await.to_string());
    within("shutdown", app.shutdown()).await.unwrap();
    seen.extend(LOGS.lock().unwrap().iter().cloned());
    for s in &seen {
        assert!(!s.contains(TEST_KEY), "the key in {s}");
    }
}

/// C4: a key saved for a second row while the core runs makes its models listed and a turn on it
/// reach its mock with the key, with no runtime restart.
#[tokio::test(flavor = "multi_thread")]
async fn live_set_providers() {
    let Some(other) = other_row() else { return };
    let keyed = keyed_row().expect("a keyed row ships");
    let a = row_server(&keyed).await;
    let b = row_server(&other).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &a.origin());
    rewrite(&mut cfg, &other, &b);
    let app = app_of(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let restarts = app
        .with_agent(async |a| a.restart_count().await)
        .await
        .unwrap()
        .unwrap();
    let listed = |models: &[pidroid_core::ui::api::types::UiModel]| {
        models.iter().any(|m| m.provider == other.id)
    };
    assert!(!listed(&app.models().await.unwrap()));
    within("key", app.set_provider_key(&other.id, TEST_KEY))
        .await
        .unwrap();
    assert!(listed(&app.models().await.unwrap()));
    let model = row_models(&other.id).remove(0).id;
    chat(&app, pick(&other.id, &model), TEXT_ANSWER).await;
    assert_eq!(keyed_requests(&b, &other), 1);
    assert!(b
        .requests()
        .iter()
        .all(|r| String::from_utf8_lossy(&r.body).contains(&model)));
    let (restarted, after) = app
        .with_agent(async |a| (a.debug_runtime_restarted().await, a.restart_count().await))
        .await
        .unwrap();
    assert!(!restarted);
    assert_eq!(after.unwrap(), restarts);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A keyed-row mock whose first answer calls `debug_count` and holds after its first event until
/// `gate` opens; every later request gets hello.
async fn held_tool_server(gate: Arc<tokio::sync::Notify>) -> ScriptedServer {
    let mut held = script(&tool_call_sse("debug_count", &json!({})));
    held.insert(1, Step::Gate(gate));
    ScriptedServer::start(vec![("/v1/messages", vec![held, script(HELLO)])]).await
}

/// Waits until `server` has seen `n` requests.
async fn requests(server: &ScriptedServer, n: usize) {
    within("requests", async {
        while server.requests().len() < n {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// The no-key refusal text (Copy).
const NO_KEY: &str = "This conversation's provider has no key. Add one in Settings → Providers, or choose another model.";

/// Review focus 3 (preflight P4 revised, C12): the keyed built-in's turn is held mid-stream; its
/// key is removed; once released, the turn's next request is refused (it never reaches the mock)
/// and the turn ends with an error. Retry then meets check 2 with the no-key text.
#[tokio::test(flavor = "multi_thread")]
async fn key_removed_mid_turn_fails_next_hop() {
    let keyed = keyed_row().expect("a keyed row ships");
    let gate = Arc::new(tokio::sync::Notify::new());
    let server = held_tool_server(gate.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_tools = true;
    let app = app_of(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let turn = {
        let app = app.clone();
        tokio::spawn(async move { app.submit_text("count", vec![]).await })
    };
    requests(&server, 1).await;
    within("remove", app.remove_provider_credential(&keyed.id))
        .await
        .unwrap();
    gate.notify_one();
    let ended = within("turn", turn).await.unwrap();
    assert!(
        ended.is_err() || !answered(&app, FIRST, "Hello there.").await,
        "the turn went on: {ended:?}"
    );
    assert_eq!(server.requests().len(), 1, "a request after the removal");
    let refused = app.retry_conversation(FIRST).await;
    assert_eq!(
        unavailable(app.retry_conversation(FIRST).await).1,
        UnavailableReason::NoKey
    );
    assert_eq!(UiError::from(refused.unwrap_err()).message, NO_KEY);
    assert_eq!(
        app.status(),
        AppStatus::Running,
        "the runtime keeps running"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review focus 3: a `setProviders` failure in the runtime leaves Rust's new routes and bindings
/// in force. The runtime still holds the removed key's placeholder, yet the turn's next request
/// is refused at egress.
#[tokio::test(flavor = "multi_thread")]
async fn set_providers_failure_still_enforced() {
    let keyed = keyed_row().expect("a keyed row ships");
    let gate = Arc::new(tokio::sync::Notify::new());
    let server = held_tool_server(gate.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_tools = true;
    let app = app_of(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    debug(&app, "debugFailSetProviders", json!([true])).await;
    let turn = {
        let app = app.clone();
        tokio::spawn(async move { app.submit_text("count", vec![]).await })
    };
    requests(&server, 1).await;
    within("remove", app.remove_provider_credential(&keyed.id))
        .await
        .unwrap();
    // The runtime kept its list: the placeholder is still there.
    let seen = debug(&app, "debugBootConfig", json!([])).await;
    assert!(
        seen["providers"]
            .as_str()
            .unwrap()
            .contains(&format!("pidroid-secret:provider-{}", keyed.id)),
        "{seen}"
    );
    gate.notify_one();
    let _ = within("turn", turn).await.unwrap();
    assert_eq!(server.requests().len(), 1, "a request after the removal");
    within("shutdown", app.shutdown()).await.unwrap();
    let policy = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let audit = policy.audit_tail(10_000).unwrap();
    assert!(
        audit.iter().any(|a| a.kind == "PlaceholderRefused"),
        "no refusal audited: {:?}",
        audit.iter().map(|a| &a.kind).collect::<Vec<_>>()
    );
}

/// Task 8 review: a failed `setProviders` is repaired without a restart. The runtime is sent the
/// current list again before it next uses a provider (here, a new conversation on the custom
/// provider saved while it failed), and by the next apply.
#[tokio::test(flavor = "multi_thread")]
async fn failed_set_providers_resent() {
    let server = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), "http://127.0.0.1:9");
    cfg.debug_tools = true;
    let app = app_of(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let runtime_has = |app: Arc<App>, id: &'static str| async move {
        let seen = debug(&app, "debugBootConfig", json!([])).await;
        seen["providers"].as_str().unwrap().contains(id)
    };
    let at = format!("{}/v1", server.origin());
    debug(&app, "debugFailSetProviders", json!([true])).await;
    within(
        "save x",
        app.save_custom_provider(custom("x", &at, false, &["m1"]), None, None),
    )
    .await
    .unwrap();
    assert!(!runtime_has(app.clone(), "custom-x").await);
    debug(&app, "debugFailSetProviders", json!([false])).await;
    chat(&app, pick("custom-x", "m1"), TEXT_ANSWER).await;
    assert_eq!(server.requests().len(), 1);

    // Failed again; the next apply (here a delete) sends the whole current list.
    debug(&app, "debugFailSetProviders", json!([true])).await;
    let other = openai_server().await;
    within(
        "save y",
        app.save_custom_provider(
            custom("y", &format!("{}/v1", other.origin()), false, &["m1"]),
            None,
            None,
        ),
    )
    .await
    .unwrap();
    assert!(!runtime_has(app.clone(), "custom-y").await);
    debug(&app, "debugFailSetProviders", json!([false])).await;
    within("delete x", app.delete_custom_provider("x"))
        .await
        .unwrap();
    assert!(runtime_has(app.clone(), "custom-y").await);
    assert!(!runtime_has(app.clone(), "custom-x").await);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review focus 5: a conversation on `custom-x`; `x` is deleted and added again on another
/// server; the conversation's next turn reaches the new server only.
#[tokio::test(flavor = "multi_thread")]
async fn readded_custom_provider_reached_only_by_its_route() {
    let first = openai_server().await;
    let second = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(test_config(dir.path(), "http://127.0.0.1:9"));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let at = |s: &ScriptedServer| format!("{}/v1", s.origin());
    within(
        "save",
        app.save_custom_provider(custom("x", &at(&first), false, &["m1"]), None, None),
    )
    .await
    .unwrap();
    let conv = chat(&app, pick("custom-x", "m1"), TEXT_ANSWER).await;
    assert_eq!(first.requests().len(), 1);
    within("delete", app.delete_custom_provider("x"))
        .await
        .unwrap();
    assert_eq!(
        unavailable(app.submit_text("again", vec![]).await).1,
        UnavailableReason::ProviderRemoved
    );
    within(
        "re-add",
        app.save_custom_provider(custom("x", &at(&second), false, &["m1"]), None, None),
    )
    .await
    .unwrap();
    assert_eq!(app.selected_conversation().as_deref(), Some(conv.as_str()));
    let out = within("submit", app.submit_text("again", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert_eq!(first.requests().len(), 1, "the old server was reached");
    assert_eq!(second.requests().len(), 1);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review focus 4 (moved from Task 7, preflight P2): a model id with `/` and `@` travels through
/// configure, the stats line, the export's `Model:` line and the `ModelUnavailable: <id>` parse.
#[tokio::test(flavor = "multi_thread")]
async fn widened_ids_round_trip() {
    const WIDE: &str = "library/llava@q4";
    let server = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::new(
        config_without_key(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    );
    cfg.export_staging = Some(cache.path().join(EXPORT_STAGING_DIR));
    let app = App::new(cfg);
    app.set_ui_visible(true);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let base = format!("{}/v1", server.origin());
    within(
        "save",
        app.save_custom_provider(custom("lan", &base, false, &[WIDE, "other"]), None, None),
    )
    .await
    .unwrap();
    let conv = chat(&app, pick("custom-lan", "other"), TEXT_ANSWER).await;
    within(
        "configure",
        app.configure_conversation(&conv, "custom-lan", WIDE, "off"),
    )
    .await
    .unwrap();
    within("submit", app.submit_text("again", vec![]))
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&server.requests()[1].body).contains(WIDE));
    let mut live = app.watch_live();
    within(
        "stats",
        live.wait_for(|l| l.agent.as_ref().is_some_and(|a| a.model_id == WIDE)),
    )
    .await
    .unwrap();
    let file = within("export", app.export_markdown(&conv, "2026-12-06 12:00"))
        .await
        .unwrap();
    let text = std::fs::read_to_string(&file.path).unwrap();
    assert!(text.contains(&format!(" Model: {WIDE}.\n")), "{text}");
    // The model is dropped from the provider: the runtime refuses it by id, which Rust parses.
    within(
        "drop the model",
        app.save_custom_provider(
            custom("lan", &base, false, &["other"]),
            Some("lan".into()),
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        unavailable(app.submit_text("once more", vec![]).await),
        (WIDE.to_owned(), UnavailableReason::ModelGone)
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// C10: image limits come from the conversation's model, not the default's.
#[tokio::test(flavor = "multi_thread")]
async fn image_limits_follow_conversation_model() {
    let keyed = keyed_row().expect("a keyed row ships");
    let server = openai_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_tools = true;
    let app = app_of(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let base = format!("{}/v1", server.origin());
    within(
        "save",
        app.save_custom_provider(custom("lan", &base, false, &["vision"]), None, None),
    )
    .await
    .unwrap();
    let default = row_models(&keyed.id).remove(0).id;
    assert_eq!(
        debug(&app, "debugConfiguredModel", json!([FIRST])).await,
        json!({"provider": keyed.id, "id": default})
    );
    within(
        "configure",
        app.configure_conversation(FIRST, "custom-lan", "vision", "off"),
    )
    .await
    .unwrap();
    assert_eq!(
        debug(&app, "debugConfiguredModel", json!([FIRST])).await,
        json!({"provider": "custom-lan", "id": "vision"})
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// One OpenAI chat-completions SSE answer calling `codemode` with `code`.
fn openai_codemode_sse(code: &str) -> String {
    let chunk = |delta: Value, finish: Value| {
        format!(
            "data: {}\n\n",
            json!({"id":"chatcmpl-x","object":"chat.completion.chunk","created":1795608000,"model":"m1",
                   "choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
        )
    };
    [
        chunk(
            json!({"role":"assistant","content":null,"tool_calls":[{"index":0,"id":"call_cm","type":"function","function":{"name":"codemode","arguments":""}}]}),
            Value::Null,
        ),
        chunk(
            json!({"tool_calls":[{"index":0,"function":{"arguments": json!({"code": code}).to_string()}}]}),
            Value::Null,
        ),
        chunk(json!({}), json!("tool_calls")),
        "data: [DONE]\n\n".to_owned(),
    ]
    .concat()
}

/// C19: with `debug_tools`, the test model provider's request goes to the conversation's
/// provider (a keyed custom provider here, not the keyed built-in the core booted on), at that
/// provider's base URL, with its key in that provider's header slot.
#[tokio::test(flavor = "multi_thread")]
async fn debug_model_provider_follows_conversation() {
    let code = r#"const [c] = await models.getAvailableOfType("classifier");
const v = await models.classify(c, { state: { x: 1 }, questions: { q: { type: "bool", instructions: "Is x one?", criteria: { true: "yes", false: "no" } } } });
text(JSON.stringify(v.answers));"#;
    let reply = vec![
        Step::Header("content-type", "application/json".into()),
        Step::Chunk(
            json!({"answers": {"q": {"type": "bool", "probability": 0.9}}})
                .to_string()
                .into_bytes(),
        ),
        Step::End,
    ];
    let custom_server = ScriptedServer::start(vec![
        (
            "/v1/chat/completions",
            vec![
                script(&openai_codemode_sse(code)),
                script(text_sse("openai-completions")),
            ],
        ),
        ("/v1/v1/pidroid-test/classify", vec![reply]),
    ])
    .await;
    let builtin_server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &builtin_server.origin());
    cfg.debug_tools = true;
    let app = app_of(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let base = format!("{}/v1", custom_server.origin());
    within(
        "save",
        app.save_custom_provider(
            custom("x", &base, true, &["m1"]),
            None,
            Some(Zeroizing::new(TEST_KEY.to_owned())),
        ),
    )
    .await
    .unwrap();
    chat(&app, pick("custom-x", "m1"), TEXT_ANSWER).await;
    let classify: Vec<_> = custom_server
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/v1/pidroid-test/classify")
        .collect();
    assert_eq!(classify.len(), 1, "{:?}", custom_server.requests());
    let headers = &classify[0].headers;
    assert!(
        headers.contains(&("authorization".into(), format!("Bearer {TEST_KEY}"))),
        "{headers:?}"
    );
    assert!(
        !headers.iter().any(|(k, _)| k == "x-api-key"),
        "{headers:?}"
    );
    assert!(builtin_server.requests().is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Phase 2i: shared origins and key-only rows ----

/// The `(header, prefix)` slot a key goes in for `api` (its preset).
fn api_slot(api: &str) -> AuthSlot {
    ApiPreset::from_api(api)
        .unwrap_or_else(|| panic!("no preset for {api}"))
        .slot()
}

/// The value of header `name` (any case) in `r`, if sent.
fn header<'a>(r: &'a Recorded, name: &str) -> Option<&'a str> {
    r.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// `r` carries `own` in `slot` only (no other header, nor its URL or body, holds it) and never
/// `other`.
#[track_caller]
fn carries_only(r: &Recorded, slot: &AuthSlot, own: &str, other: &str, what: &str) {
    assert_eq!(
        header(r, &slot.header),
        Some(format!("{}{own}", slot.prefix).as_str()),
        "{what}: {:?}",
        r.headers
    );
    let holding: Vec<_> = r.headers.iter().filter(|(_, v)| v.contains(own)).collect();
    assert_eq!(holding.len(), 1, "{what}: {own} in {holding:?}");
    let url_body = format!(
        "{}?{} {}",
        r.path,
        r.query,
        String::from_utf8_lossy(&r.body)
    );
    for v in [own, other] {
        assert!(!url_body.contains(v), "{what}: {v} in the URL or body");
    }
    assert!(
        r.headers.iter().all(|(_, v)| !v.contains(other)),
        "{what}: {other} in {:?}",
        r.headers
    );
}

/// The path of model `m`'s base URL, without a trailing `/`.
fn base_path(m: &common::RowModel) -> String {
    let base = url::Url::parse(&m.base_url).expect("a model base URL");
    base.path().trim_end_matches('/').to_owned()
}

/// A server answering each of `rows`' first model in its wire format, every request.
async fn rows_server(rows: &[&Row]) -> ScriptedServer {
    let mut routes: Vec<(&'static str, Vec<Vec<Step>>)> = Vec::new();
    for row in rows {
        let m = row_models(&row.id).remove(0);
        let path: &'static str = Box::leak(chat_path(&m).into_boxed_str());
        if !routes.iter().any(|(p, _)| *p == path) {
            routes.push((path, vec![script(text_sse(&m.api))]));
        }
    }
    ScriptedServer::start(routes).await
}

/// Preflight F14: the two shipped rows on one origin ([`common::shared_rows`]), keyed through the
/// app with distinct values, each answer a conversation on their first model; each row's requests
/// are on its own model's base path and carry only its own value, in its API's slot.
#[tokio::test(flavor = "multi_thread")]
async fn shared_origin_rows_keep_their_keys() {
    let Some((rx, ry)) = shared_rows() else {
        return;
    };
    let server = rows_server(&[&rx, &ry]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config_without_key(dir.path(), "http://127.0.0.1:9");
    rewrite(&mut cfg, &rx, &server);
    let app = app_of(cfg);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    for (row, value) in [(&rx, "key-x"), (&ry, "key-y")] {
        within("key", app.set_provider_key(&row.id, value))
            .await
            .unwrap();
    }
    let mut seen = 0;
    for (row, own, other) in [(&rx, "key-x", "key-y"), (&ry, "key-y", "key-x")] {
        let m = row_models(&row.id).remove(0);
        chat(&app, pick(&row.id, &m.id), TEXT_ANSWER).await;
        let reqs = server.requests();
        let mine = &reqs[seen..];
        seen = reqs.len();
        assert!(!mine.is_empty(), "{}: no request", row.id);
        let slot = api_slot(&m.api);
        let prefix = format!("{}/", base_path(&m));
        for r in mine {
            assert!(
                r.path.starts_with(&prefix),
                "{}: {} is not on {prefix}",
                row.id,
                r.path
            );
            carries_only(r, &slot, own, other, &row.id);
        }
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// J47's checks (P6): two custom providers on one base URL, one keyless and one keyed, each
/// answer a conversation; only the keyed one's request carries its key, neither carries the
/// provider tag, and Fetch models on the keyless one lists the mock's models.
#[tokio::test(flavor = "multi_thread")]
async fn customs_share_base_url() {
    const BASE: &str = "http://llm.test/v1";
    let server = ScriptedServer::start(vec![
        (
            "/v1/chat/completions",
            vec![script(text_sse("openai-completions"))],
        ),
        (
            "/v1/models",
            vec![vec![
                Step::Header("content-type", "application/json".into()),
                Step::Chunk(
                    json!({"object": "list", "data": [
                        {"id": "m1", "object": "model"},
                        {"id": "lan-a", "object": "model"},
                        {"id": "lan-b", "object": "model"},
                    ]})
                    .to_string()
                    .into_bytes(),
                ),
                Step::End,
            ]],
        ),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config_without_key(dir.path(), "http://127.0.0.1:9");
    cfg.origin_rewrites
        .push(("http://llm.test".into(), server.origin()));
    let app = app_of(cfg);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    within(
        "save one",
        app.save_custom_provider(custom("one", BASE, false, &["m1"]), None, None),
    )
    .await
    .unwrap();
    within(
        "save two",
        app.save_custom_provider(
            custom("two", BASE, true, &["m2"]),
            None,
            Some(Zeroizing::new(TEST_KEY.to_owned())),
        ),
    )
    .await
    .unwrap();
    assert_eq!(app.status(), AppStatus::Running);
    chat(&app, pick("custom-one", "m1"), TEXT_ANSWER).await;
    chat(&app, pick("custom-two", "m2"), TEXT_ANSWER).await;
    let reqs = server.requests();
    let of = |model: &str| -> Vec<&Recorded> {
        reqs.iter()
            .filter(|r| serde_json::from_slice::<Value>(&r.body).is_ok_and(|b| b["model"] == model))
            .collect()
    };
    let (one, two) = (of("m1"), of("m2"));
    assert!(!one.is_empty() && !two.is_empty(), "{reqs:?}");
    assert_eq!(one.len() + two.len(), reqs.len(), "{reqs:?}");
    let bearer = format!("Bearer {TEST_KEY}");
    for r in &two {
        assert_eq!(
            header(r, "authorization"),
            Some(bearer.as_str()),
            "{:?}",
            r.headers
        );
    }
    for r in &one {
        assert_eq!(header(r, "authorization"), None, "{:?}", r.headers);
    }
    for r in &reqs {
        assert_eq!(header(r, "x-pidroid-provider"), None, "{:?}", r.headers);
        assert!(
            r.headers
                .iter()
                .all(|(_, v)| !v.contains("pidroid-secret:")),
            "a placeholder was sent: {:?}",
            r.headers
        );
    }
    let fetched = within("fetch", app.fetch_provider_models("one"))
        .await
        .unwrap();
    assert_eq!(fetched.ids, ["lan-a", "lan-b"]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review focus 1: a custom provider on the keyed built-in's origin and model base path, with its
/// own key and local network off; a conversation on each keeps the two keys apart.
#[tokio::test(flavor = "multi_thread")]
async fn custom_on_builtin_origin_keeps_keys_apart() {
    const CUSTOM_KEY: &str = "custom-key";
    let row = keyed_row().expect("a keyed row ships");
    let m = row_models(&row.id).remove(0);
    let row_path: &'static str = Box::leak(chat_path(&m).into_boxed_str());
    let base = format!("{}{}", row.origin, base_path(&m));
    let custom_path: &'static str =
        Box::leak(format!("{}/chat/completions", base_path(&m)).into_boxed_str());
    let server = ScriptedServer::start(vec![
        (row_path, vec![script(text_sse(&m.api))]),
        (custom_path, vec![script(text_sse("openai-completions"))]),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config_without_key(dir.path(), "http://127.0.0.1:9");
    rewrite(&mut cfg, &row, &server);
    let app = app_of(cfg);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    within("key", app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    let mut mine = custom("mine", &base, true, &["m1"]);
    mine.local_network = false;
    within(
        "save",
        app.save_custom_provider(mine, None, Some(Zeroizing::new(CUSTOM_KEY.to_owned()))),
    )
    .await
    .unwrap();
    chat(&app, pick(&row.id, &m.id), TEXT_ANSWER).await;
    let seen = server.requests().len();
    assert!(seen > 0);
    chat(&app, pick("custom-mine", "m1"), TEXT_ANSWER).await;
    let reqs = server.requests();
    let slot = api_slot(&m.api);
    for r in &reqs[..seen] {
        assert_eq!(r.path, row_path);
        carries_only(r, &slot, TEST_KEY, CUSTOM_KEY, &row.id);
    }
    assert!(reqs.len() > seen, "no request from mine");
    let bearer = api_slot("openai-completions");
    for r in &reqs[seen..] {
        assert_eq!(r.path, custom_path);
        carries_only(r, &bearer, CUSTOM_KEY, TEST_KEY, "mine");
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review focus 5: with both shared-origin rows keyed, removing the first row's key leaves the
/// second's: a new turn on the second answers with its key; a turn on the first is refused with
/// the no-key reason before any request.
#[tokio::test(flavor = "multi_thread")]
async fn removing_one_shared_row_key_leaves_other() {
    let Some((rx, ry)) = shared_rows() else {
        return;
    };
    let server = rows_server(&[&rx, &ry]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config_without_key(dir.path(), "http://127.0.0.1:9");
    rewrite(&mut cfg, &rx, &server);
    let app = app_of(cfg);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    for (row, value) in [(&rx, "key-x"), (&ry, "key-y")] {
        within("key", app.set_provider_key(&row.id, value))
            .await
            .unwrap();
    }
    let (mx, my) = (row_models(&rx.id).remove(0), row_models(&ry.id).remove(0));
    let first = chat(&app, pick(&rx.id, &mx.id), TEXT_ANSWER).await;
    let second = chat(&app, pick(&ry.id, &my.id), TEXT_ANSWER).await;
    within("remove", app.remove_provider_credential(&rx.id))
        .await
        .unwrap();
    let before = server.requests().len();
    assert_eq!(
        app.selected_conversation().as_deref(),
        Some(second.as_str())
    );
    let out = within("second turn", app.submit_text("again", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let reqs = server.requests();
    assert!(reqs.len() > before, "the second row's turn sent nothing");
    let slot = api_slot(&my.api);
    for r in &reqs[before..] {
        carries_only(r, &slot, "key-y", "key-x", &ry.id);
    }
    let before = reqs.len();
    within("open", app.open_conversation(&first)).await.unwrap();
    let refused = app.submit_text("again", vec![]).await;
    assert_eq!(UiError::from(refused.unwrap_err()).message, NO_KEY);
    assert_eq!(
        unavailable(app.submit_text("again", vec![]).await).1,
        UnavailableReason::NoKey
    );
    assert_eq!(
        server.requests().len(),
        before,
        "a request from the keyless row"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review focus 7 (R2): a key-only row ([`common::key_only_rows`]), keyed with no default model
/// set, adds no model to the picker, and a new conversation still needs a model chosen.
#[tokio::test(flavor = "multi_thread")]
async fn key_only_row_never_chats() {
    const NO_DEFAULT: &str = "No default model yet. Choose a model for this conversation.";
    for row in key_only_rows() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_of(config_without_default(dir.path(), "http://127.0.0.1:9"));
        assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
        within("key", app.set_provider_key(&row.id, TEST_KEY))
            .await
            .unwrap();
        let ids: Vec<String> = row_models(&row.id).into_iter().map(|m| m.id).collect();
        assert!(!ids.is_empty(), "{}: no models", row.id);
        let listed: Vec<_> = app
            .models()
            .await
            .unwrap()
            .into_iter()
            .filter(|m| m.provider == row.id || ids.contains(&m.id))
            .map(|m| format!("{}/{}", m.provider, m.id))
            .collect();
        assert!(listed.is_empty(), "{}: the picker lists {listed:?}", row.id);
        let refused = app.new_conversation(None).await;
        assert_eq!(
            UiError::from(refused.unwrap_err()).message,
            NO_DEFAULT,
            "{}",
            row.id
        );
        within("shutdown", app.shutdown()).await.unwrap();
    }
}
