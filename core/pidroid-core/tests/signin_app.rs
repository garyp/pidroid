//! Plan 2h Task 6: the sign-in session and the `App` calls (spec "Sign-in session", C12–C14,
//! C17, C20; plan Decisions 5, 14, 15, 18; pre-flight F2, F4, F5, F10, F19).
//!
//! Each test drives the mock OAuth server's authorize page as a browser would: it GETs the
//! authorize URL the core built, takes the `Allow` (or `Deny`) link and GETs it, which reaches the
//! core's loopback listener. No test uses a real account or key (C9).

use crate::common;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use common::{config_without_key, row_models, test_cipher, within};
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppError, AppStatus, DebugSignIn};
use pidroid_core::datadir::DataDir;
use pidroid_core::models::AgentChoice;
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::auth_origins;
use pidroid_core::secrets::{Credential, SecretStore};
use pidroid_core::signin::session::{SignInStart, SignInState};
use pidroid_core::surfaces::SURFACES_DB;
use pidroid_core::ui::api::types::UiProvider;
use pidroid_core::waker::RecordingPlatform;
use serde_json::Value;
use test_support::mock_provider::{MockProvider, OAuthArm, MOCK_TEST_CLIENT_ID};
use tokio::sync::watch;

const NOT_THIS: &str = "Sign-in failed: the pasted address is not this sign-in's";
const SIWC_ORDER: [&str; 11] = [
    "client_id",
    "agent_name_hint",
    "ext_agent_host_id",
    "response_type",
    "redirect_uri",
    "resource",
    "scope",
    "state",
    "code_challenge",
    "code_challenge_method",
    "nonce",
];

// ---- logs (the `Capture` pattern of `tests/providers_runtime.rs`) ----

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

// ---- set-up ----

struct Env {
    mock: MockProvider,
    dir: tempfile::TempDir,
    app: Arc<App>,
}

/// The sign-in overrides of the desktop tests (Decision 5): the mock's client id, any port.
fn debug_sign_in() -> DebugSignIn {
    DebugSignIn {
        client_id: Some(MOCK_TEST_CLIENT_ID.into()),
        port: Some(0),
        timeout: None,
    }
}

/// An app over a fresh data directory with no key, every built-in and auth origin rewritten to
/// a fresh mock, started.
async fn env_with(debug: DebugSignIn) -> Env {
    env_with_cfg(debug, |_| {}).await
}

/// [`env_with`] with `edit` applied to the app's config.
async fn env_with_cfg(debug: DebugSignIn, edit: impl FnOnce(&mut AppConfig)) -> Env {
    let mock = MockProvider::start(0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut agent = config_without_key(dir.path(), &mock.origin());
    for o in auth_origins() {
        if !agent.origin_rewrites.iter().any(|(from, _)| *from == o) {
            agent.origin_rewrites.push((o, mock.origin()));
        }
    }
    // `debugBootConfig` (no_token_exposure) needs the runtime's debug tools.
    agent.debug_tools = true;
    let mut cfg = AppConfig::new(agent, RecordingPlatform::new());
    cfg.debug_sign_in = Some(debug);
    edit(&mut cfg);
    let app = App::new(cfg);
    let status = within("start", app.start(false)).await;
    assert!(
        matches!(status, AppStatus::Running | AppStatus::Failed(_)),
        "{status:?}"
    );
    Env { mock, dir, app }
}

async fn env() -> Env {
    env_with(debug_sign_in()).await
}

/// [`env`] left `Failed` by a surface store of another version, which is then removed, so the
/// next boot succeeds. Every boot waits for `gate` (`AppConfig::debug_boot_gate`); the start's
/// own is let through.
async fn env_failed_gated(gate: Arc<tokio::sync::Notify>) -> Env {
    gate.notify_one();
    let mut db = None;
    let e = env_with_cfg(debug_sign_in(), |cfg| {
        let dir = cfg.agent.data_dir.join("db");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(SURFACES_DB);
        rusqlite::Connection::open(&file)
            .unwrap()
            .pragma_update(None, "user_version", 1)
            .unwrap();
        db = Some(file);
        cfg.debug_boot_gate = Some(gate);
    })
    .await;
    assert!(matches!(e.app.status(), AppStatus::Failed(_)));
    std::fs::remove_file(db.unwrap()).unwrap();
    e
}

fn plain() -> reqwest::Client {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// GETs `url`: its status and body.
async fn get(url: &str) -> Result<(u16, String), reqwest::Error> {
    let r = plain().get(url).send().await?;
    let status = r.status().as_u16();
    Ok((status, r.text().await?))
}

/// The `href` of the link labelled `label` in the mock's page.
fn link(html: &str, label: &str) -> String {
    let end = html
        .find(&format!("\">{label}</a>"))
        .unwrap_or_else(|| panic!("no {label} link in {html}"));
    let start = html[..end].rfind("href=\"").unwrap() + 6;
    html[start..end]
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
}

/// The browser's first step: opens the authorize page and returns its `label` link.
async fn page_link(url: &str, label: &str) -> String {
    let (status, html) = get(url).await.unwrap();
    assert_eq!(status, 200, "authorize page: {html}");
    link(&html, label)
}

async fn allow(s: &SignInStart) -> String {
    page_link(&s.url, "Allow").await
}

async fn start(app: &Arc<App>, provider: &str, method: &str) -> SignInStart {
    within("start_sign_in", app.start_sign_in(provider, method))
        .await
        .unwrap()
}

fn terminal(s: &SignInState) -> bool {
    !matches!(s, SignInState::Waiting | SignInState::Exchanging)
}

/// Every state `rx` shows from now on until a terminal one, in order (the current one first).
fn collect(mut rx: watch::Receiver<SignInState>) -> tokio::task::JoinHandle<Vec<SignInState>> {
    tokio::spawn(async move {
        let mut seen = vec![rx.borrow_and_update().clone()];
        while !terminal(seen.last().unwrap()) {
            if rx.changed().await.is_err() {
                break;
            }
            seen.push(rx.borrow_and_update().clone());
        }
        seen
    })
}

/// Waits until `rx` shows a state `pred` accepts, and returns it.
async fn until(
    rx: &mut watch::Receiver<SignInState>,
    pred: impl Fn(&SignInState) -> bool,
) -> SignInState {
    within("sign-in state", rx.wait_for(|s| pred(s)))
        .await
        .expect("the session's state")
        .clone()
}

async fn end_of(rx: &mut watch::Receiver<SignInState>) -> SignInState {
    until(rx, terminal).await
}

async fn provider(app: &App, id: &str) -> UiProvider {
    app.providers()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap()
}

fn failed(reason: &str) -> SignInState {
    SignInState::Failed {
        reason: reason.into(),
    }
}

fn done(provider: &str) -> SignInState {
    SignInState::Done {
        provider: provider.into(),
    }
}

/// The text of a refused call.
#[track_caller]
fn text<T: std::fmt::Debug>(r: Result<T, AppError>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(v) => panic!("expected a refusal, got {v:?}"),
    }
}

/// The port of `s`'s redirect.
fn redirect_port(s: &SignInStart) -> u16 {
    let url = url::Url::parse(&s.url).unwrap();
    let redirect = url
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri" || k == "callback_url")
        .unwrap()
        .1
        .into_owned();
    url::Url::parse(&redirect).unwrap().port().unwrap()
}

/// Whether `127.0.0.1:<port>` can be bound again.
fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Whether `127.0.0.1:<port>` is free within 5 s. For an end the listener answered the browser
/// for: the session publishes the end, then closes the listener once its answer is written
/// (`SignInSession::run`), so the port frees just after the end is seen.
async fn port_freed(port: u16) -> bool {
    let t0 = std::time::Instant::now();
    while !port_free(port) {
        if t0.elapsed() > Duration::from_secs(5) {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    true
}

/// A full sign-in through the browser; the final state.
async fn sign_in(app: &Arc<App>, provider: &str, method: &str) -> SignInState {
    let s = start(app, provider, method).await;
    let mut rx = app.watch_sign_in(&s.id).unwrap();
    let (status, _) = get(&allow(&s).await).await.unwrap();
    assert_eq!(status, 200);
    end_of(&mut rx).await
}

/// The data directory's `SignIn` audit rows' `(provider, method, outcome)`, oldest first, and
/// every row's text. The app must be shut down.
fn audit(dir: &std::path::Path) -> (Vec<(String, String, String)>, Vec<String>) {
    let dd = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let rows = PolicyStore::in_data_dir(dd)
        .unwrap()
        .audit_tail(10_000)
        .unwrap();
    let texts = rows
        .iter()
        .map(|r| format!("{} {}", r.kind, r.detail))
        .collect();
    let mut sign_ins: Vec<_> = rows
        .into_iter()
        .filter(|r| r.kind == "SignIn")
        .map(|r| {
            let f = |k: &str| r.detail[k].as_str().unwrap().to_string();
            (f("provider"), f("method"), f("outcome"))
        })
        .collect();
    sign_ins.reverse();
    (sign_ins, texts)
}

fn install_id_row(dir: &std::path::Path) -> Option<String> {
    let dd = DataDir::open(dir.to_path_buf()).unwrap();
    let c = rusqlite::Connection::open(dd.policy_db()).unwrap();
    c.query_row(
        "SELECT value_json FROM settings WHERE key = 'install_id'",
        [],
        |r| r.get(0),
    )
    .ok()
}

fn query(url: &str) -> Vec<(String, String)> {
    url::Url::parse(url)
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn param(url: &str, key: &str) -> String {
    query(url)
        .into_iter()
        .find(|(k, _)| k == key)
        .unwrap_or_else(|| panic!("no {key} in {url}"))
        .1
}

fn is_uuid_v4(s: &str) -> bool {
    let b = s.as_bytes();
    s.len() == 36
        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
        && s.chars()
            .enumerate()
            .all(|(i, c)| [8, 13, 18, 23].contains(&i) || matches!(c, '0'..='9' | 'a'..='f'))
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}

/// The OpenRouter row's first model, at level `off`.
fn openrouter_model() -> AgentChoice {
    AgentChoice {
        provider: "openrouter".into(),
        model_id: row_models("openrouter").remove(0).id,
        thinking_level: "off".into(),
    }
}

// ---- the flows ----

/// OpenRouter end to end on a stopped core with no key: the authorize URL is the mock's `/auth`
/// with a random callback path; `Allow` gets the success page; the states run `Waiting`,
/// `Exchanging`, `Done`; the provider is `Signed in` with `openrouter_oauth`; the core boots and
/// a turn on an OpenRouter model is answered with the new key.
#[tokio::test(flavor = "multi_thread")]
async fn openrouter_sign_in_end_to_end() {
    let e = env().await;
    // Long enough that the `Exchanging` state is seen.
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(200)));
    let s = start(&e.app, "openrouter", "openrouter_oauth").await;
    assert_eq!(s.provider_name, "OpenRouter");
    assert_eq!(s.method_label, "Sign in with OpenRouter");
    let url = url::Url::parse(&s.url).unwrap();
    assert_eq!(url.origin().ascii_serialization(), e.mock.origin());
    assert_eq!(url.path(), "/auth");
    let keys: Vec<String> = query(&s.url).into_iter().map(|(k, _)| k).collect();
    assert_eq!(
        keys,
        ["callback_url", "code_challenge", "code_challenge_method"]
    );
    let callback = param(&s.url, "callback_url");
    let port = redirect_port(&s);
    let suffix = callback
        .strip_prefix(&format!("http://127.0.0.1:{port}/oauth/callback/"))
        .unwrap_or_else(|| panic!("callback {callback}"));
    assert!(is_uuid_v4(suffix), "{suffix}");
    assert_eq!(param(&s.url, "code_challenge").len(), 43);
    assert_eq!(param(&s.url, "code_challenge_method"), "S256");

    let states = collect(e.app.watch_sign_in(&s.id).unwrap());
    let (status, page) = get(&allow(&s).await).await.unwrap();
    assert_eq!(status, 200);
    assert!(
        page.contains("PiDroid is signed in to OpenRouter. You can close this tab."),
        "{page}"
    );
    let states = within("states", states).await.unwrap();
    assert_eq!(
        states,
        [
            SignInState::Waiting,
            SignInState::Exchanging,
            done("OpenRouter")
        ]
    );

    let p = provider(&e.app, "openrouter").await;
    assert_eq!(p.status_text, "Signed in");
    assert_eq!(p.active_method.as_deref(), Some("openrouter_oauth"));
    assert_eq!(e.app.status(), AppStatus::Running);

    let conv = within("new", e.app.new_conversation(Some(openrouter_model())))
        .await
        .unwrap();
    let out = within("submit", e.app.submit_text("say it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let transcript = e
        .app
        .with_agent(async |a| a.transcript_of(Some(&conv)).await)
        .await
        .unwrap()
        .unwrap();
    assert!(
        transcript
            .iter()
            .any(|(role, t)| role == "assistant" && t.contains("(auth ok)")),
        "{transcript:?}"
    );
    // The session ended: its id is gone.
    assert!(e.app.watch_sign_in(&s.id).is_err());
    e.app.shutdown().await.unwrap();
}

/// Review Focus 4: a ChatGPT sign-in on a fresh data directory boots the stopped core.
#[tokio::test(flavor = "multi_thread")]
async fn signin_boots_stopped_agent() {
    let e = env().await;
    assert_eq!(e.app.status(), AppStatus::Running);
    assert_eq!(sign_in(&e.app, "openai", "chatgpt").await, done("OpenAI"));
    assert_eq!(e.app.status(), AppStatus::Running);
    let p = provider(&e.app, "openai").await;
    assert_eq!(p.status_text, "Signed in");
    assert_eq!(p.active_method.as_deref(), Some("chatgpt"));
    e.app.shutdown().await.unwrap();
}

/// The ChatGPT authorize URL carries every parameter in upstream's order
/// (`OA/openai-chatgpt.js` L204–217), with PiDroid's own name and the install id, which stays
/// the same across sign-ins and is kept in `policy.db`'s `settings` (C17).
#[tokio::test(flavor = "multi_thread")]
async fn siwc_authorize_params() {
    let e = env().await;
    let s = start(&e.app, "openai", "chatgpt").await;
    assert_eq!(s.provider_name, "OpenAI");
    assert_eq!(s.method_label, "Sign in with ChatGPT");
    let url = url::Url::parse(&s.url).unwrap();
    assert_eq!(url.origin().ascii_serialization(), e.mock.origin());
    assert_eq!(url.path(), "/api/accounts/authorize");
    let q = query(&s.url);
    let keys: Vec<&str> = q.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, SIWC_ORDER);
    let v = |k: &str| param(&s.url, k);
    assert_eq!(v("client_id"), "pidroid-test-client");
    assert_eq!(v("agent_name_hint"), "PiDroid");
    let host_id = v("ext_agent_host_id");
    let id = host_id.strip_prefix("urn:uuid:").unwrap().to_string();
    assert!(is_uuid_v4(&id), "{host_id}");
    assert_eq!(v("response_type"), "code");
    assert_eq!(
        v("redirect_uri"),
        format!("http://127.0.0.1:{}/auth/callback", redirect_port(&s))
    );
    assert_eq!(v("resource"), "https://api.openai.com/v1");
    assert_eq!(
        v("scope"),
        "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct"
    );
    assert!(s.url.contains("scope=openid+profile+email"), "{}", s.url);
    assert_eq!(v("state").len(), 43);
    assert_eq!(v("code_challenge").len(), 43);
    assert_eq!(v("code_challenge_method"), "S256");
    assert_eq!(v("nonce").len(), 43);
    assert_ne!(v("state"), v("nonce"));
    let now = SystemTimeMs::now();
    assert!((s.expires_at_ms - (now + 300_000)).abs() < 60_000);

    let again = start(&e.app, "openai", "chatgpt").await;
    assert_eq!(param(&again.url, "ext_agent_host_id"), host_id);
    assert_ne!(param(&again.url, "state"), v("state"));
    e.app.cancel_sign_in(&again.id, false);
    e.app.shutdown().await.unwrap();
    assert_eq!(install_id_row(e.dir.path()), Some(format!("\"{id}\"")));
}

struct SystemTimeMs;

impl SystemTimeMs {
    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    }
}

/// C2: without the test override the URL carries the build's client id, `dynamic_agent_client`.
#[tokio::test(flavor = "multi_thread")]
async fn siwc_default_client_id() {
    let e = env_with(DebugSignIn {
        client_id: None,
        ..debug_sign_in()
    })
    .await;
    let s = start(&e.app, "openai", "chatgpt").await;
    assert_eq!(param(&s.url, "client_id"), "dynamic_agent_client");
    e.app.cancel_sign_in(&s.id, false);
    e.app.shutdown().await.unwrap();
}

/// The stored ChatGPT credential keeps the issued client id and the expiry the answer gave.
#[tokio::test(flavor = "multi_thread")]
async fn siwc_stores_meta_client_id() {
    let e = env().await;
    assert_eq!(sign_in(&e.app, "openai", "chatgpt").await, done("OpenAI"));
    let now = SystemTimeMs::now();
    e.app.shutdown().await.unwrap();
    let dd = Arc::new(DataDir::open(e.dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let store = SecretStore::open(dd.secrets_file(), test_cipher(e.dir.path()), policy);
    let (binding, cred) = store
        .credential_for_test("provider-openai")
        .unwrap()
        .unwrap();
    assert_eq!(binding.method, "chatgpt");
    let Credential::Oauth(o) = cred else {
        panic!("not an oauth credential")
    };
    assert_eq!(o.method, "chatgpt");
    assert!(o.access.starts_with("mock-access-"));
    assert!(o.refresh.starts_with("mock-refresh-"));
    assert_eq!(
        o.meta.unwrap().get("clientId").map(String::as_str),
        Some("pidroid-test-issued")
    );
    assert!(
        (o.expires_ms - (now + 3_600_000)).abs() < 60_000,
        "{}",
        o.expires_ms
    );
    assert!(o
        .scopes
        .unwrap()
        .contains(&"chatgpt.tokens.use.direct".to_string()));
}

/// F5: the pasted address and the browser race for one code; it is exchanged once.
#[tokio::test(flavor = "multi_thread")]
async fn paste_and_browser_race() {
    let e = env().await;
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(300)));
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    let browser = tokio::spawn({
        let href = href.clone();
        async move { get(&href).await.map(|(status, _)| status) }
    });
    until(&mut rx, |s| *s == SignInState::Exchanging).await;
    within("paste", e.app.finish_sign_in(&s.id, &href))
        .await
        .unwrap();
    assert_eq!(end_of(&mut rx).await, done("OpenAI"));
    assert_eq!(browser.await.unwrap().unwrap(), 200);
    assert_eq!(e.mock.oauth_exchanges(), 1);
    e.app.shutdown().await.unwrap();
}

/// F2: a sign-in with the core stopped and one with it running each leave `started` then `ok`,
/// and no row holds a token.
#[tokio::test(flavor = "multi_thread")]
async fn audit_rows_running_and_stopped() {
    let e = env().await;
    assert_eq!(
        sign_in(&e.app, "openrouter", "openrouter_oauth").await,
        done("OpenRouter")
    );
    assert_eq!(e.app.status(), AppStatus::Running);
    assert_eq!(sign_in(&e.app, "openai", "chatgpt").await, done("OpenAI"));
    e.app.shutdown().await.unwrap();
    let (rows, texts) = audit(e.dir.path());
    let row = |p: &str, m: &str, o: &str| (p.to_string(), m.to_string(), o.to_string());
    assert_eq!(
        rows,
        [
            row("openrouter", "openrouter_oauth", "started"),
            row("openrouter", "openrouter_oauth", "ok"),
            row("openai", "chatgpt", "started"),
            row("openai", "chatgpt", "ok"),
        ]
    );
    let tokens = e.mock.issued_tokens();
    assert!(!tokens.is_empty());
    for t in &texts {
        for tok in &tokens {
            assert!(!t.contains(tok.as_str()), "{t}");
        }
    }
}

/// `Deny` and a plan that is not eligible end the sign-in with the provider's code.
#[tokio::test(flavor = "multi_thread")]
async fn deny_fails_with_code() {
    let e = env().await;
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let (status, page) = get(&page_link(&s.url, "Deny").await).await.unwrap();
    assert_eq!(status, 400);
    assert!(page.contains("Sign-in did not finish. Return to PiDroid to try again."));
    assert_eq!(
        end_of(&mut rx).await,
        failed("Sign-in failed: OpenAI answered access_denied")
    );

    e.mock.arm_oauth(OAuthArm::NotEligible);
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let (status, _) = get(&allow(&s).await).await.unwrap();
    assert_eq!(status, 400);
    assert_eq!(
        end_of(&mut rx).await,
        failed("Sign-in failed: OpenAI answered not_eligible")
    );
    assert_eq!(e.mock.oauth_exchanges(), 0);
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(
        rows.last().unwrap().2,
        "failed: OpenAI answered not_eligible"
    );
}

/// A failed exchange answers the browser 502 and stores nothing.
#[tokio::test(flavor = "multi_thread")]
async fn exchange_failure_502_and_failed() {
    let e = env().await;
    e.mock.arm_oauth(OAuthArm::MissingScope);
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let (status, page) = get(&allow(&s).await).await.unwrap();
    assert_eq!(status, 502);
    assert!(page.contains("Sign-in did not finish."));
    assert_eq!(
        end_of(&mut rx).await,
        failed("Sign-in failed: the plan lacks API access (chatgpt.tokens.use.direct)")
    );
    let p = provider(&e.app, "openai").await;
    assert_eq!(p.active_method, None);
    assert_eq!(e.app.status(), AppStatus::Running);
    e.app.shutdown().await.unwrap();
}

/// A fixed port another app holds fails the start with the Copy text naming the port.
#[tokio::test(flavor = "multi_thread")]
async fn busy_fixed_port() {
    let held = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    let e = env_with(DebugSignIn {
        port: Some(port),
        ..debug_sign_in()
    })
    .await;
    let r = e.app.start_sign_in("openai", "chatgpt").await;
    assert!(matches!(r, Err(AppError::Failed(_))), "{r:?}");
    assert_eq!(
        text(r),
        format!("Sign-in failed: port {port} is in use by another app; close it and try again")
    );
    e.app.shutdown().await.unwrap();
}

/// Class D (Decision 20; Phase 4b G2, `busy_fixed_port` on the real port): a local app squatting
/// on Sign in with ChatGPT's own port, 1455, before the start makes the sign-in fail closed with
/// the port Copy: no listener, no authorize URL, nothing stored, and the core stays
/// without a provider.
#[tokio::test(flavor = "multi_thread")]
async fn port_squatted_fails_closed() {
    // Held for the whole test; if another process holds 1455 already, the start must fail
    // the same way.
    let _held = std::net::TcpListener::bind(("127.0.0.1", 1455));
    let e = env_with(DebugSignIn {
        port: None,
        ..debug_sign_in()
    })
    .await;
    let r = e.app.start_sign_in("openai", "chatgpt").await;
    assert_eq!(
        text(r),
        "Sign-in failed: port 1455 is in use by another app; close it and try again"
    );
    assert_eq!(e.mock.oauth_exchanges(), 0);
    let p = provider(&e.app, "openai").await;
    assert_eq!(p.active_method, None);
    assert_eq!(e.app.status(), AppStatus::Running);
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert!(
        rows.iter().all(|(_, _, outcome)| outcome != "ok"),
        "{rows:?}"
    );
}

/// The timeout ends the sign-in and frees its port.
#[tokio::test(flavor = "multi_thread")]
async fn timeout_ends() {
    let e = env_with(DebugSignIn {
        timeout: Some(Duration::from_millis(200)),
        ..debug_sign_in()
    })
    .await;
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    assert_eq!(end_of(&mut rx).await, SignInState::TimedOut);
    assert!(port_free(redirect_port(&s)));
    assert!(e.app.watch_sign_in(&s.id).is_err());
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(rows.last().unwrap().2, "timed_out");
}

/// A cancel ends the sign-in and closes its listener.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_ends_and_frees_port() {
    let e = env().await;
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    e.app.cancel_sign_in(&s.id, false);
    assert_eq!(end_of(&mut rx).await, SignInState::Cancelled);
    assert!(get(&href).await.is_err(), "the old redirect still answers");
    assert!(port_free(redirect_port(&s)));
    assert_eq!(e.mock.oauth_exchanges(), 0);
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(rows.last().unwrap().2, "cancelled");
}

/// Decision 7: Kotlin found no browser.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_no_browser() {
    let e = env().await;
    let s = start(&e.app, "openrouter", "openrouter_oauth").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    e.app.cancel_sign_in(&s.id, true);
    assert_eq!(end_of(&mut rx).await, failed("Sign-in failed: no browser"));
    assert!(port_free(redirect_port(&s)));
    e.app.shutdown().await.unwrap();
}

/// A cancel during the exchange wins (rulings, I1): the exchange already sent finishes, but
/// nothing is stored, the sign-in ends `Cancelled`, and the old credential stays.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_during_exchange_stores_nothing() {
    let e = env().await;
    within("key", e.app.set_provider_key("openai", "test-key"))
        .await
        .unwrap();
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(300)));
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    let browser = tokio::spawn(async move { get(&href).await.map(|(status, _)| status) });
    until(&mut rx, |s| *s == SignInState::Exchanging).await;
    e.app.cancel_sign_in(&s.id, false);
    // The browser's connection may be closed meanwhile.
    assert_eq!(end_of(&mut rx).await, SignInState::Cancelled);
    let _ = browser.await.unwrap();
    assert_eq!(
        e.mock.oauth_exchanges(),
        1,
        "the exchange already sent was abandoned"
    );
    let p = provider(&e.app, "openai").await;
    assert_eq!(p.status_text, "Key stored");
    assert_eq!(p.active_method.as_deref(), Some("api_key"));
    assert!(port_free(redirect_port(&s)));
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(rows.last().unwrap().2, "cancelled");
}

/// A cancel after the exchange but before the store (here: while the store waits for
/// `boot_lock`) wins (2h ruling 11): nothing is stored and the sign-in ends `Cancelled`.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_before_store_stores_nothing() {
    let e = env().await;
    let s = start(&e.app, "openrouter", "openrouter_oauth").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    // Hold `boot_lock` so the store waits behind it once the exchange is done.
    let (locked, release) = (
        Arc::new(tokio::sync::Notify::new()),
        Arc::new(tokio::sync::Notify::new()),
    );
    let app = e.app.clone();
    let (l, r) = (locked.clone(), release.clone());
    let hold = tokio::spawn(async move { app.debug_hold_boot_lock(l, r).await });
    within("lock held", locked.notified()).await;
    let browser = tokio::spawn(async move { get(&href).await.map(|(status, _)| status) });
    within("exchange", async {
        while e.mock.oauth_exchanges() < 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // Let the finished exchange reach the store, parked on `boot_lock`.
    tokio::time::sleep(Duration::from_millis(300)).await;
    e.app.cancel_sign_in(&s.id, false);
    release.notify_one();
    hold.await.unwrap();
    assert_eq!(end_of(&mut rx).await, SignInState::Cancelled);
    let _ = browser.await.unwrap();
    let p = provider(&e.app, "openrouter").await;
    assert_ne!(
        p.status_text, "Key stored",
        "the cancelled sign-in stored a key"
    );
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(rows.last().unwrap().2, "cancelled");
}

/// Ruling 11 (Phase 4b G2): a cancel once the credential is written is too late. Here the
/// store has written the key and the stopped core's boot waits on a gate when the cancel comes:
/// the sign-in still ends `Done`, its message stays `Signed in to OpenRouter.`, and the key is
/// stored.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_after_store_is_done() {
    use pidroid_core::ui::api::types::UiSignInState;
    let gate = Arc::new(tokio::sync::Notify::new());
    let e = env_failed_gated(gate.clone()).await;
    let s = start(&e.app, "openrouter", "openrouter_oauth").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    let browser = tokio::spawn(async move { get(&href).await.map(|(status, _)| status) });
    // The store wrote the key, then began booting the failed core (status `Starting`), which
    // waits on the gate.
    within("store written, boot begun", async {
        while e.app.status() != AppStatus::Starting {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert_eq!(*rx.borrow(), SignInState::Exchanging);
    e.app.cancel_sign_in(&s.id, false);
    // The cancel closes the listener; give it time to land before the boot goes on.
    tokio::time::sleep(Duration::from_millis(100)).await;
    gate.notify_one();
    let end = end_of(&mut rx).await;
    assert_eq!(end, done("OpenRouter"));
    assert_eq!(
        UiSignInState::from(end).message.as_deref(),
        Some("Signed in to OpenRouter.")
    );
    let _ = browser.await.unwrap();
    assert_eq!(
        provider(&e.app, "openrouter").await.status_text,
        "Signed in"
    );
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(rows.last().unwrap().2, "ok");
}

/// Class D (Decision 20; Phase 4b G2): guessing `state` is bounded. 32 callbacks with a wrong
/// `state` each get 400 and the sign-in keeps waiting; the 33rd request ends it with the Copy
/// `Sign-in failed: too many requests reached the sign-in`, nothing is exchanged or stored, and
/// the port is free.
#[tokio::test(flavor = "multi_thread")]
async fn state_guessing_bounded() {
    let e = env().await;
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    let state = param(&href, "state");
    for i in 0..32 {
        let guess = href.replace(&format!("state={state}"), &format!("state=guess-{i}"));
        let (status, _) = get(&guess).await.unwrap();
        assert_eq!(status, 400, "guess {i}");
        assert_eq!(*rx.borrow(), SignInState::Waiting, "guess {i}");
    }
    // The 33rd, even with the right `state`, is over the cap.
    let (status, _) = get(&href).await.unwrap();
    assert_eq!(status, 429);
    assert_eq!(
        end_of(&mut rx).await,
        failed("Sign-in failed: too many requests reached the sign-in")
    );
    assert_eq!(e.mock.oauth_exchanges(), 0);
    assert!(port_freed(redirect_port(&s)).await);
    assert_eq!(provider(&e.app, "openai").await.active_method, None);
    e.app.shutdown().await.unwrap();
}

/// C14: one sign-in at a time; a new start cancels the running one.
#[tokio::test(flavor = "multi_thread")]
async fn new_start_cancels_running() {
    let e = env().await;
    let first = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&first.id).unwrap();
    let href = allow(&first).await;
    let second = start(&e.app, "openrouter", "openrouter_oauth").await;
    assert_ne!(first.id, second.id);
    assert_eq!(end_of(&mut rx).await, SignInState::Cancelled);
    assert!(get(&href).await.is_err());
    assert!(e.app.watch_sign_in(&first.id).is_err());
    assert_eq!(
        *e.app.watch_sign_in(&second.id).unwrap().borrow(),
        SignInState::Waiting
    );
    e.app.shutdown().await.unwrap();
}

/// C14: a stored API key is replaced only by a sign-in that succeeds.
#[tokio::test(flavor = "multi_thread")]
async fn replace_only_on_success() {
    let e = env().await;
    within("key", e.app.set_provider_key("openai", "test-key"))
        .await
        .unwrap();
    assert_eq!(provider(&e.app, "openai").await.status_text, "Key stored");

    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    get(&page_link(&s.url, "Deny").await).await.unwrap();
    assert!(matches!(end_of(&mut rx).await, SignInState::Failed { .. }));
    let p = provider(&e.app, "openai").await;
    assert_eq!(p.status_text, "Key stored");
    assert_eq!(p.active_method.as_deref(), Some("api_key"));

    assert_eq!(sign_in(&e.app, "openai", "chatgpt").await, done("OpenAI"));
    let p = provider(&e.app, "openai").await;
    assert_eq!(p.status_text, "Signed in");
    assert_eq!(p.active_method.as_deref(), Some("chatgpt"));
    let names: Vec<String> = e
        .app
        .secrets()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .filter(|n| n == "provider-openai")
        .collect();
    assert_eq!(names.len(), 1);
    e.app.shutdown().await.unwrap();
    let dd = Arc::new(DataDir::open(e.dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let store = SecretStore::open(dd.secrets_file(), test_cipher(e.dir.path()), policy);
    let (_, cred) = store
        .credential_for_test("provider-openai")
        .unwrap()
        .unwrap();
    assert!(matches!(cred, Credential::Oauth(_)), "the key is gone");
}

/// C13: the pasted address completes the sign-in with no page served.
#[tokio::test(flavor = "multi_thread")]
async fn paste_completes() {
    let e = env().await;
    let s = start(&e.app, "openrouter", "openrouter_oauth").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    within("paste", e.app.finish_sign_in(&s.id, &href))
        .await
        .unwrap();
    assert_eq!(end_of(&mut rx).await, done("OpenRouter"));
    assert_eq!(e.mock.oauth_exchanges(), 1);
    assert!(port_free(redirect_port(&s)));
    assert_eq!(
        provider(&e.app, "openrouter").await.status_text,
        "Signed in"
    );
    e.app.shutdown().await.unwrap();
}

/// Review Focus 5: what the paste accepts and refuses.
#[tokio::test(flavor = "multi_thread")]
async fn paste_variants() {
    let e = env().await;
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    let port = redirect_port(&s);
    let state = param(&href, "state");
    let refused = [
        href.replace("127.0.0.1", "localhost"),
        href.replace(
            &format!(":{port}/"),
            &format!(":{}/", port.wrapping_add(1).max(1)),
        ),
        href.replace("/auth/callback", "/auth/callbacks"),
        href.replace(&format!("state={state}"), "state=wrong"),
        href.replace("http://", "https://"),
        s.url.clone(),
        String::new(),
        "not a url".into(),
    ];
    for bad in &refused {
        let r = e.app.finish_sign_in(&s.id, bad).await;
        assert_eq!(text(r), NOT_THIS, "{bad}");
        assert_eq!(*rx.borrow(), SignInState::Waiting, "{bad}");
    }
    assert_eq!(e.mock.oauth_exchanges(), 0);
    within("paste", e.app.finish_sign_in(&s.id, &format!(" {href}\n")))
        .await
        .unwrap();
    assert_eq!(end_of(&mut rx).await, done("OpenAI"));

    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    within("paste", e.app.finish_sign_in(&s.id, &format!("{href}#x")))
        .await
        .unwrap();
    assert_eq!(end_of(&mut rx).await, done("OpenAI"));
    assert_eq!(e.mock.oauth_exchanges(), 2);
    e.app.shutdown().await.unwrap();
}

/// Unknown providers and methods, and ended or unknown ids.
#[tokio::test(flavor = "multi_thread")]
async fn invalid_arguments() {
    let e = env().await;
    for (p, m) in [
        ("nope", "chatgpt"),
        ("openai", "openrouter_oauth"),
        ("openai", "api_key"),
        ("openrouter", "nope"),
    ] {
        let r = e.app.start_sign_in(p, m).await;
        assert!(matches!(r, Err(AppError::Invalid(_))), "{p} {m}: {r:?}");
    }
    assert!(matches!(
        e.app.watch_sign_in("nope"),
        Err(AppError::Invalid(_))
    ));
    assert!(matches!(
        e.app.finish_sign_in("nope", "http://127.0.0.1:1/").await,
        Err(AppError::Invalid(_))
    ));
    e.app.cancel_sign_in("nope", false);
    e.app.shutdown().await.unwrap();
}

/// App shutdown ends the sign-in and closes its listener.
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_ends_sign_in() {
    let e = env().await;
    let s = start(&e.app, "openai", "chatgpt").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    e.app.shutdown().await.unwrap();
    assert_eq!(end_of(&mut rx).await, SignInState::Cancelled);
    assert!(port_free(redirect_port(&s)));
    assert!(get(&href).await.is_err());
}

/// Tokens never leave Rust: not in the provider list, the states, the audit rows, the runtime's
/// boot config and provider list, or the logs.
#[tokio::test(flavor = "multi_thread")]
async fn no_token_exposure() {
    capture_logs();
    let e = env().await;
    let mut seen: Vec<String> = Vec::new();
    for (p, m) in [("openai", "chatgpt"), ("openrouter", "openrouter_oauth")] {
        let s = start(&e.app, p, m).await;
        seen.push(format!("{s:?}"));
        let states = collect(e.app.watch_sign_in(&s.id).unwrap());
        get(&allow(&s).await).await.unwrap();
        for st in within("states", states).await.unwrap() {
            seen.push(format!("{st:?}"));
        }
    }
    seen.push(format!("{:?}", e.app.providers().await.unwrap()));
    let boot = e
        .app
        .with_agent(async |a| a.debug_call("agent", "debugBootConfig", "[]").await)
        .await
        .unwrap()
        .unwrap();
    let boot: Value = serde_json::from_str(&boot).unwrap();
    assert!(
        boot.to_string().contains("pidroid-secret:provider-openai"),
        "{boot}"
    );
    seen.push(boot.to_string());
    e.app.shutdown().await.unwrap();
    let (_, rows) = audit(e.dir.path());
    seen.extend(rows);
    seen.extend(LOGS.lock().unwrap().iter().cloned());
    let tokens = e.mock.issued_tokens();
    assert_eq!(tokens.len(), 3, "{tokens:?}");
    for text in &seen {
        for tok in &tokens {
            assert!(!text.contains(tok.as_str()), "{tok} in {text}");
        }
        assert!(!text.contains("mock-code-"), "{text}");
    }
}

/// The timeout does not end an exchange already sent: its result decides the outcome.
#[tokio::test(flavor = "multi_thread")]
async fn timeout_does_not_end_a_claimed_exchange() {
    let e = env_with(DebugSignIn {
        timeout: Some(Duration::from_millis(500)),
        ..debug_sign_in()
    })
    .await;
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(1000)));
    let s = start(&e.app, "openrouter", "openrouter_oauth").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let t0 = Instant::now();
    let (status, _) = get(&allow(&s).await).await.unwrap();
    assert!(t0.elapsed() >= Duration::from_millis(900));
    assert_eq!(status, 200);
    assert_eq!(end_of(&mut rx).await, done("OpenRouter"));
    e.app.shutdown().await.unwrap();
}

/// Fix round 1: a sign-in that just ended through the browser may still be closing its fixed
/// port; a new sign-in on that port at once retries the bind briefly and succeeds.
#[tokio::test(flavor = "multi_thread")]
async fn restart_on_fixed_port_after_browser_end() {
    let port = {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        probe.local_addr().unwrap().port()
    };
    let e = env_with(DebugSignIn {
        port: Some(port),
        ..debug_sign_in()
    })
    .await;
    // Each round's sign-in ends through the browser, and the next starts on the same port as
    // soon as `Done` is published, while the listener is still answering the browser.
    let mut s = start(&e.app, "openai", "chatgpt").await;
    for _ in 0..6 {
        assert_eq!(redirect_port(&s), port);
        let mut rx = e.app.watch_sign_in(&s.id).unwrap();
        let href = allow(&s).await;
        let browser = tokio::spawn(async move { get(&href).await.map(|(status, _)| status) });
        assert_eq!(end_of(&mut rx).await, done("OpenAI"));
        s = start(&e.app, "openai", "chatgpt").await;
        assert_eq!(browser.await.unwrap().unwrap(), 200);
    }
    e.app.cancel_sign_in(&s.id, false);
    e.app.shutdown().await.unwrap();
}
