//! Phase 5 Task 8: the MCP sign-in session, the `App` calls and what Settings shows (design "The
//! sign-in session" 1–6, D8, D17, P6, P8, P10; preflight F5, F6, F11, F30).
//!
//! Each test drives the mock authorization server's authorize page as a browser would: it GETs
//! the authorize URL the core built, takes the `Allow` link and GETs it, which reaches the core's
//! loopback listener. `https://mcp.test` and `https://as.test` are rewritten to the mock. No test
//! uses a real account or key.

use crate::common;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use common::{config_without_key, keyed_row, test_cipher, within, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus, DebugSignIn};
use pidroid_core::datadir::DataDir;
use pidroid_core::mcp::{self, McpAuth, McpAuthState, McpNeed, McpState, McpStore};
use pidroid_core::policy::NoticeKind;
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::auth_origins;
use pidroid_core::secrets::{Credential, OAuthCredential, SecretStore};
use pidroid_core::signin::session::{SignInStart, SignInState};
use pidroid_core::ui::api::types::{UiMcpServer, UiMcpServerInput, UiSignIn};
use pidroid_core::waker::RecordingPlatform;
use test_support::mock_provider::{
    Iss, McpOAuthArm, McpOAuthConfig, MockProvider, MOCK_TEST_CLIENT_ID,
};
use tokio::sync::watch;

const SERVER_URL: &str = "https://mcp.test/mcp-oauth";
const CANCELLED: &str = "Sign-in cancelled.";

// ---- logs (the `Capture` pattern of `tests/signin_app.rs`) ----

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
    mcp: Arc<McpState>,
}

/// An app over a fresh data directory with no key (no agent runs: `missing_key`, or `paused`),
/// every built-in, auth and MCP test origin rewritten to a fresh mock.
async fn env_with(paused: bool, edit: impl FnOnce(&mut AppConfig)) -> Env {
    let mock = MockProvider::start(0).unwrap();
    mock.configure_mcp_oauth(McpOAuthConfig::default());
    let dir = tempfile::tempdir().unwrap();
    let mut agent = config_without_key(dir.path(), &mock.origin());
    for o in auth_origins()
        .into_iter()
        .chain(["https://mcp.test".to_owned(), "https://as.test".to_owned()])
    {
        if !agent.origin_rewrites.iter().any(|(from, _)| *from == o) {
            agent.origin_rewrites.push((o, mock.origin()));
        }
    }
    let mcp = agent.mcp.clone();
    let mut cfg = AppConfig::new(agent, RecordingPlatform::new());
    cfg.debug_sign_in = Some(DebugSignIn {
        client_id: Some(MOCK_TEST_CLIENT_ID.into()),
        port: Some(0),
        timeout: None,
    });
    edit(&mut cfg);
    let app = App::new(cfg);
    let want = if paused {
        AppStatus::Paused
    } else {
        AppStatus::MissingKey
    };
    assert_eq!(within("start", app.start(paused)).await, want);
    Env {
        mock,
        dir,
        app,
        mcp,
    }
}

async fn env() -> Env {
    env_with(false, |_| {}).await
}

fn input(name: &str, auth_kind: &str) -> UiMcpServerInput {
    UiMcpServerInput {
        original_name: None,
        name: name.into(),
        url: if name == "s" {
            SERVER_URL.into()
        } else {
            format!("https://mcp.test/{name}")
        },
        description: String::new(),
        on: true,
        local_network: false,
        auth_kind: auth_kind.into(),
        auth_header: None,
        client_id: None,
        token: None,
        clear_token: false,
    }
}

async fn add(app: &App, name: &str, auth_kind: &str) {
    within("save", app.save_mcp_server(input(name, auth_kind)))
        .await
        .unwrap();
}

fn plain() -> reqwest::Client {
    #[allow(deprecated)] // ring has no post-quantum key exchange; see rustls 0.23.48
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

async fn get(url: &str) -> (u16, String) {
    let r = plain().get(url).send().await.unwrap();
    let status = r.status().as_u16();
    (status, r.text().await.unwrap())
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

/// The browser's first step: opens the authorize page and returns its `Allow` link.
async fn allow(s: &SignInStart) -> String {
    let (status, html) = get(&s.url).await;
    assert_eq!(status, 200, "authorize page: {html}");
    link(&html, "Allow")
}

async fn start(app: &Arc<App>, server: &str) -> SignInStart {
    within("start_mcp_sign_in", app.start_mcp_sign_in(server))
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

async fn end_of(rx: &mut watch::Receiver<SignInState>) -> SignInState {
    within("sign-in state", rx.wait_for(terminal))
        .await
        .expect("the session's state")
        .clone()
}

/// A full sign-in to `server` through the browser; the final state.
async fn sign_in(app: &Arc<App>, server: &str) -> SignInState {
    let s = start(app, server).await;
    let mut rx = app.watch_sign_in(&s.id).unwrap();
    let (status, _) = get(&allow(&s).await).await;
    assert_eq!(status, 200);
    end_of(&mut rx).await
}

fn done(server: &str) -> SignInState {
    SignInState::Done {
        provider: server.into(),
    }
}

fn failed(reason: &str) -> SignInState {
    SignInState::Failed {
        reason: format!("Sign-in failed: {reason}"),
    }
}

async fn one(app: &App, name: &str) -> UiMcpServer {
    app.mcp_servers()
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no server {name}"))
}

/// The credential stored under `mcp-<server>`, read from the data directory (no agent runs).
fn stored(dir: &std::path::Path, server: &str) -> Option<OAuthCredential> {
    let dd = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let store = SecretStore::open(dd.secrets_file(), test_cipher(dir), policy);
    let (binding, cred) = store
        .credential_for_test(&mcp::secret_name(server))
        .unwrap()?;
    assert_eq!(binding.method, "mcp_oauth");
    match cred {
        Credential::Oauth(o) => Some(o),
        Credential::ApiKey { .. } => panic!("an API key under mcp-{server}"),
    }
}

fn auth_of(dir: &std::path::Path, server: &str) -> Option<McpAuth> {
    McpStore::open(&dir.join("config"))
        .unwrap()
        .get(server)
        .unwrap()
        .auth
        .clone()
}

/// The data directory's `McpSignIn` audit rows' `(server, outcome, issuer_host)`, oldest first,
/// and every row's text. The app must be shut down.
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
    let mut mcp: Vec<_> = rows
        .into_iter()
        .filter(|r| r.kind == "McpSignIn")
        .map(|r| {
            let f = |k: &str| r.detail[k].as_str().unwrap().to_string();
            (f("server"), f("outcome"), f("issuer_host"))
        })
        .collect();
    mcp.reverse();
    (mcp, texts)
}

/// Stores the test key and opens the app, which boots the agent.
async fn run_agent(app: &Arc<App>) -> AppStatus {
    let row = keyed_row().expect("a built-in ships");
    within("key", app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    within("open", app.app_opened()).await
}

/// Server `name` once Settings shows it in `state`.
async fn in_state(app: &App, name: &str, state: &str) -> UiMcpServer {
    within(&format!("{name} {state}"), async {
        loop {
            let s = one(app, name).await;
            if s.state == state {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

/// The running agent's open `McpSignInNeeded` notices for `server`.
async fn sign_in_notices(app: &App, server: &str) -> usize {
    app.with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::McpSignInNeeded && n.detail["server"] == server)
        .count()
}

fn param(url: &str, key: &str) -> Option<String> {
    url::Url::parse(url)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

/// The text of a refused call.
#[track_caller]
fn text<T: std::fmt::Debug>(r: Result<T, AppError>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(v) => panic!("expected a refusal, got {v:?}"),
    }
}

// ---- the flows ----

/// Final review M3: Settings' `Signed in at <host>` names the host the user confirmed (the
/// authorize endpoint's, with its port), not the issuer's, when the two differ.
#[tokio::test(flavor = "multi_thread")]
async fn signed_in_host_is_the_confirmed_one() {
    const LOGIN: &str = "https://login.test:8443";
    let e = env_with(false, |cfg| {
        let rewrites = &mut cfg.agent.origin_rewrites;
        let mock = rewrites
            .iter()
            .find(|(from, _)| from == "https://as.test")
            .map(|(_, to)| to.clone())
            .unwrap();
        rewrites.push((LOGIN.into(), mock));
    })
    .await;
    e.mock.configure_mcp_oauth(McpOAuthConfig {
        authorization_endpoint_override: Some(format!("{LOGIN}/oauth/authorize")),
        ..Default::default()
    });
    add(&e.app, "s", "oauth").await;
    let s = start(&e.app, "s").await;
    assert_eq!(s.auth_host.as_deref(), Some("login.test:8443"));
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    assert_eq!(get(&allow(&s).await).await.0, 200);
    assert_eq!(end_of(&mut rx).await, done("s"));
    let shown = one(&e.app, "s").await;
    assert_eq!(
        (shown.has_token, shown.auth_host.as_deref()),
        (true, Some("login.test:8443"))
    );
}

/// Design "The sign-in session" 1–5 end to end with DCR: the authorize URL, the confirm host,
/// the exchange's form and the stored credential, audited without a token.
#[tokio::test(flavor = "multi_thread")]
async fn sign_in_happy_path() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    let s = start(&e.app, "s").await;
    let mock = url::Url::parse(&e.mock.origin()).unwrap();
    let url = url::Url::parse(&s.url).unwrap();
    assert_eq!(url.host_str(), mock.host_str(), "{}", s.url);
    assert_eq!(url.path(), "/oauth/authorize");
    for (k, v) in [
        ("response_type", "code"),
        ("resource", SERVER_URL),
        ("code_challenge_method", "S256"),
        ("scope", "mcp.read offline_access"),
        ("prompt", "consent"),
    ] {
        assert_eq!(param(&s.url, k).as_deref(), Some(v), "{k} in {}", s.url);
    }
    assert_eq!(param(&s.url, "nonce"), None);
    let redirect = param(&s.url, "redirect_uri").unwrap();
    assert!(
        redirect.starts_with("http://127.0.0.1:") && redirect.ends_with("/callback"),
        "{redirect}"
    );
    assert!(param(&s.url, "client_id")
        .unwrap()
        .starts_with("mcp-client-"));
    assert_eq!(s.auth_host.as_deref(), Some("as.test"));
    assert_eq!(
        (s.provider_name.as_str(), s.method_label.as_str()),
        ("s", "Sign in")
    );
    let ui = UiSignIn::from(s.clone());
    assert_eq!(ui.auth_host.as_deref(), Some("as.test"));
    assert!(!format!("{ui:?}").contains("state="), "{ui:?}");

    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let (status, _) = get(&allow(&s).await).await;
    assert_eq!(status, 200);
    assert_eq!(end_of(&mut rx).await, done("s"));

    let form = e.mock.mcp_oauth_counts().last_token_form.unwrap();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["resource"], SERVER_URL);
    assert_eq!(form["redirect_uri"], redirect);
    assert_eq!(form["code_verifier"], "<set>");
    assert!(form["client_id"].starts_with("mcp-client-"), "{form:?}");

    let shown = one(&e.app, "s").await;
    assert!(shown.has_token, "{shown:?}");
    assert_eq!(shown.auth_kind, "oauth");
    assert_eq!(shown.auth_host.as_deref(), Some("as.test"));
    assert_eq!(shown.sign_in_need, None);
    assert_eq!(shown.state, "stopped", "no agent runs");

    let o = stored(e.dir.path(), "s").expect("a sign-in");
    assert_eq!(o.method, "mcp_oauth");
    assert!(o.access.starts_with("mcp-access-"));
    assert!(o.refresh.starts_with("mcp-refresh-"));
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    assert!(
        (o.expires_ms - (now + 3_600_000)).abs() < 60_000,
        "{}",
        o.expires_ms
    );
    assert_eq!(
        o.scopes,
        Some(vec!["mcp.read".to_owned(), "offline_access".to_owned()])
    );
    let meta = mcp::oauth::McpMeta::from_map(o.meta.as_ref().unwrap()).unwrap();
    assert_eq!(meta.issuer, "https://as.test");
    assert_eq!(meta.token_endpoint, "https://as.test/oauth/token");
    assert_eq!(meta.registration, mcp::oauth::Registration::Dcr);
    assert_eq!(meta.redirect_uri, redirect);
    assert_eq!(meta.resource, SERVER_URL);
    assert_eq!(meta.server_url, SERVER_URL);
    assert_eq!(meta.client_id, form["client_id"]);

    e.app.shutdown().await.unwrap();
    let (rows, texts) = audit(e.dir.path());
    assert_eq!(
        rows,
        vec![
            ("s".into(), "started".into(), "as.test".into()),
            ("s".into(), "stored".into(), "as.test".into()),
        ]
    );
    for t in texts {
        assert!(
            !t.contains("mcp-access-") && !t.contains("mcp-refresh-"),
            "{t}"
        );
    }
}

/// Design step 5 and preflight F6: an `auth: null` server that signs in becomes `oauth`, and
/// the sign-in is not a save: its read-only opt-in and pins stay.
#[tokio::test(flavor = "multi_thread")]
async fn null_auth_becomes_oauth() {
    let e = env().await;
    add(&e.app, "s", "none").await;
    McpStore::open(&e.dir.path().join("config"))
        .unwrap()
        .set_read_only_auto(
            "s",
            Some(mcp::McpPins {
                tools: [("search".to_string(), [3u8; 32])].into(),
                instructions: None,
            }),
        )
        .unwrap();
    assert_eq!(one(&e.app, "s").await.auth_kind, "none");
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    assert_eq!(
        auth_of(e.dir.path(), "s"),
        Some(McpAuth::OAuth { client_id: None })
    );
    let s = McpStore::open(&e.dir.path().join("config"))
        .unwrap()
        .get("s")
        .unwrap()
        .clone();
    assert!(s.read_only_auto && s.pins.is_some(), "{s:?}");
    let shown = one(&e.app, "s").await;
    assert_eq!((shown.auth_kind.as_str(), shown.has_token), ("oauth", true));
    assert!(stored(e.dir.path(), "s").is_some());
    e.app.shutdown().await.unwrap();
}

/// D17: a stored sign-in and a sign-out each bump the server's generation.
#[tokio::test(flavor = "multi_thread")]
async fn generation_bumps_on_sign_in_and_out() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    let g0 = e.mcp.generation("s");
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    let g1 = e.mcp.generation("s");
    assert!(g1 > g0, "{g0} → {g1}");
    within("sign out", e.app.sign_out_mcp_server("s"))
        .await
        .unwrap();
    assert!(e.mcp.generation("s") > g1);
    e.app.shutdown().await.unwrap();
}

/// Design "UI touchpoints": `Sign out` deletes the credential and keeps `auth.kind = oauth`;
/// the server then needs a sign-in. A server that does not sign in cannot sign out.
#[tokio::test(flavor = "multi_thread")]
async fn sign_out_keeps_kind() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    add(&e.app, "plain", "none").await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    within("sign out", e.app.sign_out_mcp_server("s"))
        .await
        .unwrap();
    assert_eq!(
        auth_of(e.dir.path(), "s"),
        Some(McpAuth::OAuth { client_id: None })
    );
    assert!(stored(e.dir.path(), "s").is_none());
    let shown = one(&e.app, "s").await;
    assert!(!shown.has_token);
    assert_eq!(shown.auth_host, None);
    assert_eq!(
        (shown.state.as_str(), shown.sign_in_need.as_deref()),
        ("sign-in-needed", Some("sign-in"))
    );
    assert!(text(e.app.sign_out_mcp_server("plain").await).contains("plain does not sign in"));
    assert!(text(e.app.sign_out_mcp_server("nope").await).contains("No server is named nope"));
    e.app.shutdown().await.unwrap();
}

/// C14 extended to MCP: one sign-in at a time, app-wide. An MCP start ends a running provider
/// sign-in, and a provider start ends a running MCP sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn one_sign_in_at_a_time() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    let p = within(
        "provider",
        e.app.start_sign_in("openrouter", "openrouter_oauth"),
    )
    .await
    .unwrap();
    let mut prx = e.app.watch_sign_in(&p.id).unwrap();
    let m = start(&e.app, "s").await;
    assert_eq!(end_of(&mut prx).await, SignInState::Cancelled);
    let mut mrx = e.app.watch_sign_in(&m.id).unwrap();
    let p2 = within(
        "provider",
        e.app.start_sign_in("openrouter", "openrouter_oauth"),
    )
    .await
    .unwrap();
    assert_eq!(end_of(&mut mrx).await, SignInState::Cancelled);
    assert!(e.app.watch_sign_in(&m.id).is_err());
    e.app.cancel_sign_in(&p2.id, false);
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(
        rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
        ["started", "cancelled"]
    );
}

/// How many AS metadata requests the mock saw.
fn as_metadata_requests(mock: &MockProvider) -> usize {
    mock.mcp_oauth_counts()
        .metadata_paths
        .iter()
        .filter(|p| p.starts_with("/.well-known/oauth-authorization-server"))
        .count()
}

/// Waits until the mock has seen more than `before` AS metadata requests.
async fn metadata_requested(mock: &MockProvider, before: usize) {
    within("the metadata request", async {
        while as_metadata_requests(mock) <= before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn redirect_port(uri: &str) -> u16 {
    url::Url::parse(uri).unwrap().port().unwrap()
}

/// P8: a cancel while discovery waits on a stalled metadata answer ends the start with
/// `Sign-in cancelled.` at once; nothing is registered, no session or listener exists, and the
/// next start works. The server has a stored DCR client, so a start that went on would bind its
/// redirect port: that port stays free past the stall.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_during_discovery() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    let meta =
        mcp::oauth::McpMeta::from_map(stored(e.dir.path(), "s").unwrap().meta.as_ref().unwrap())
            .unwrap();
    let port = redirect_port(&meta.redirect_uri);
    let registered = e.mock.mcp_oauth_counts().registrations;
    let before = as_metadata_requests(&e.mock);
    e.mock
        .arm_mcp_oauth(McpOAuthArm::StallMetadata(Duration::from_secs(1)));
    let app = e.app.clone();
    let t0 = Instant::now();
    let starting = tokio::spawn(async move { app.start_mcp_sign_in("s").await });
    metadata_requested(&e.mock, before).await;
    e.app.cancel_mcp_sign_in_start();
    let r = within("the cancelled start", starting).await.unwrap();
    assert_eq!(text(r), CANCELLED);
    assert!(t0.elapsed() < Duration::from_secs(1), "{:?}", t0.elapsed());
    // Past the stall: nothing went on to bind, register or exchange.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(port_free(port), "the stored client's port {port} is bound");
    let counts = e.mock.mcp_oauth_counts();
    assert_eq!((counts.registrations, counts.exchanges), (registered, 1));
    // A cancel with no start under way does nothing; the next start goes through.
    e.app.cancel_mcp_sign_in_start();
    let s = start(&e.app, "s").await;
    e.app.cancel_sign_in(&s.id, false);
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(
        rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
        ["started", "stored", "started", "cancelled"],
        "the cancelled start never started a session"
    );
}

/// Review I3 (C14): a second MCP start ends one still discovering with `Sign-in cancelled.`,
/// and the second stays cancellable while it discovers in turn.
#[tokio::test(flavor = "multi_thread")]
async fn second_start_ends_first() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    add(&e.app, "t", "oauth").await;
    e.mock
        .arm_mcp_oauth(McpOAuthArm::StallMetadata(Duration::from_secs(30)));
    let app = e.app.clone();
    let first = tokio::spawn(async move { app.start_mcp_sign_in("s").await });
    metadata_requested(&e.mock, 0).await;
    e.mock
        .arm_mcp_oauth(McpOAuthArm::StallMetadata(Duration::from_secs(30)));
    let app = e.app.clone();
    let second = tokio::spawn(async move { app.start_mcp_sign_in("t").await });
    let r = within("the first start", first).await.unwrap();
    assert_eq!(text(r), CANCELLED);
    metadata_requested(&e.mock, 1).await;
    e.app.cancel_mcp_sign_in_start();
    let r = within("the second start", second).await.unwrap();
    assert_eq!(text(r), CANCELLED);
    // Neither started a session; a third start goes through, and its cancel ends it.
    let s = start(&e.app, "s").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    e.app.cancel_sign_in(&s.id, false);
    assert_eq!(end_of(&mut rx).await, SignInState::Cancelled);
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(e.dir.path());
    assert_eq!(
        rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
        ["started", "cancelled"]
    );
}

/// Shutdown right after a cancel waits for that cancel's end: when it returns, the sign-in has
/// ended `Cancelled` and its `cancelled` audit row is written, so nothing writes to the data dir
/// after shutdown (a restore replaces it next). Repeated: the cancel's end runs on a task of its
/// own, and shutdown used to return before it.
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_waits_for_a_cancel() {
    for round in 0..5 {
        let e = env().await;
        add(&e.app, "s", "oauth").await;
        let s = start(&e.app, "s").await;
        let rx = e.app.watch_sign_in(&s.id).unwrap();
        e.app.cancel_sign_in(&s.id, false);
        e.app.shutdown().await.unwrap();
        assert_eq!(*rx.borrow(), SignInState::Cancelled, "round {round}");
        let (rows, _) = audit(e.dir.path());
        assert_eq!(
            rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
            ["started", "cancelled"],
            "round {round}"
        );
    }
}

/// Task 12 review I1: a cancel (here shutdown's) that reaches an MCP start while it is ending
/// the running sign-in does not drop that end halfway: when shutdown returns, the running
/// sign-in has ended `Cancelled` and its `cancelled` row is written. The window is a few
/// milliseconds, so the shutdown comes at a range of delays after the second start, over many
/// rounds (stress-backed: run it with `--stress-count` to be sure).
#[tokio::test(flavor = "multi_thread")]
async fn cancel_while_a_start_ends_the_running_one() {
    for round in 0..20u64 {
        let e = env().await;
        add(&e.app, "s", "oauth").await;
        add(&e.app, "t", "oauth").await;
        let s = start(&e.app, "s").await;
        let rx = e.app.watch_sign_in(&s.id).unwrap();
        let app = e.app.clone();
        let second = tokio::spawn(async move { app.start_mcp_sign_in("t").await });
        tokio::time::sleep(Duration::from_micros(round * 150)).await;
        within("shutdown", e.app.shutdown()).await.unwrap();
        let _ = within("the second start", second).await;
        assert_eq!(*rx.borrow(), SignInState::Cancelled, "round {round}");
        let (rows, _) = audit(e.dir.path());
        assert!(
            rows.iter().any(|r| r.0 == "s" && r.1 == "cancelled"),
            "round {round}: {rows:?}"
        );
    }
}

/// Review I3 (C14): a provider start ends an MCP start still discovering at once, rather than
/// waiting behind its discovery budget.
#[tokio::test(flavor = "multi_thread")]
async fn provider_start_ends_mcp_discovery() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    e.mock
        .arm_mcp_oauth(McpOAuthArm::StallMetadata(Duration::from_secs(30)));
    let app = e.app.clone();
    let mcp_start = tokio::spawn(async move { app.start_mcp_sign_in("s").await });
    metadata_requested(&e.mock, 0).await;
    let t0 = Instant::now();
    let p = within(
        "provider",
        e.app.start_sign_in("openrouter", "openrouter_oauth"),
    )
    .await
    .unwrap();
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    let r = within("the MCP start", mcp_start).await.unwrap();
    assert_eq!(text(r), CANCELLED);
    let mut rx = e.app.watch_sign_in(&p.id).unwrap();
    assert_eq!(*rx.borrow_and_update(), SignInState::Waiting);
    e.app.cancel_sign_in(&p.id, false);
    assert_eq!(end_of(&mut rx).await, SignInState::Cancelled);
    e.app.shutdown().await.unwrap();
}

/// Review I1: a save that changes the server while its sign-in is in the browser wins. The
/// callback's sign-in is refused (`<name> changed during the sign-in`), nothing is stored and
/// `auth` stays as the user chose. A sign-out in between is refused too; a description edit is
/// no change to the sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn changed_during_sign_in() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    let mut edit = input("s", "none");
    edit.original_name = Some("s".into());

    // oauth → None while in the browser.
    let s = start(&e.app, "s").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    within("save", e.app.save_mcp_server(edit.clone()))
        .await
        .unwrap();
    let (status, _) = get(&href).await;
    assert_eq!(status, 502);
    assert_eq!(
        end_of(&mut rx).await,
        failed("s changed during the sign-in")
    );
    assert_eq!(e.mock.mcp_oauth_counts().exchanges, 1);
    assert!(stored(e.dir.path(), "s").is_none());
    assert_eq!(auth_of(e.dir.path(), "s"), None);
    assert_eq!(one(&e.app, "s").await.auth_kind, "none");

    // A sign-out while a second sign-in is in the browser.
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    let s = start(&e.app, "s").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    within("sign out", e.app.sign_out_mcp_server("s"))
        .await
        .unwrap();
    get(&href).await;
    assert_eq!(
        end_of(&mut rx).await,
        failed("s changed during the sign-in")
    );
    assert!(stored(e.dir.path(), "s").is_none());

    // A description edit is not a change to the sign-in.
    let s = start(&e.app, "s").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    edit.auth_kind = "oauth".into();
    edit.description = "Docs".into();
    within("save", e.app.save_mcp_server(edit)).await.unwrap();
    get(&href).await;
    assert_eq!(end_of(&mut rx).await, done("s"));
    assert!(stored(e.dir.path(), "s").is_some());
    e.app.shutdown().await.unwrap();
}

/// D13: an authorization response whose `iss` names another sign-in service ends the sign-in
/// before its code is read; nothing is exchanged or stored.
#[tokio::test(flavor = "multi_thread")]
async fn iss_mismatch_ends() {
    let e = env().await;
    e.mock.configure_mcp_oauth(McpOAuthConfig {
        iss: Iss::Wrong,
        ..McpOAuthConfig::default()
    });
    add(&e.app, "s", "oauth").await;
    let s = start(&e.app, "s").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let (status, _) = get(&allow(&s).await).await;
    assert_eq!(status, 400);
    assert_eq!(
        end_of(&mut rx).await,
        failed("the answer came from another sign-in service")
    );
    assert_eq!(e.mock.mcp_oauth_counts().exchanges, 0);
    assert!(stored(e.dir.path(), "s").is_none());
    assert!(!one(&e.app, "s").await.has_token);
    e.app.shutdown().await.unwrap();
}

/// C13 for MCP: the pasted address completes the sign-in and stores the same credential.
#[tokio::test(flavor = "multi_thread")]
async fn paste_path() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    let s = start(&e.app, "s").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    within("paste", e.app.finish_sign_in(&s.id, &href))
        .await
        .unwrap();
    assert_eq!(end_of(&mut rx).await, done("s"));
    let o = stored(e.dir.path(), "s").expect("a sign-in");
    assert_eq!(o.method, "mcp_oauth");
    assert!(o.access.starts_with("mcp-access-"));
    let meta = mcp::oauth::McpMeta::from_map(o.meta.as_ref().unwrap()).unwrap();
    assert_eq!(meta.issuer, "https://as.test");
    e.app.shutdown().await.unwrap();
}

/// 2h C14: a second sign-in that fails keeps the first one's credential. It reuses the stored
/// DCR client on the same port (`PMO/loopback.js`), so nothing is registered again.
#[tokio::test(flavor = "multi_thread")]
async fn failure_keeps_old_sign_in() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    let first = stored(e.dir.path(), "s").unwrap();
    let registered = e.mock.mcp_oauth_counts().registrations;
    e.mock.arm_mcp_oauth(McpOAuthArm::InvalidGrant);
    let s = start(&e.app, "s").await;
    assert_eq!(
        param(&s.url, "redirect_uri"),
        Some(
            mcp::oauth::McpMeta::from_map(first.meta.as_ref().unwrap())
                .unwrap()
                .redirect_uri
        )
    );
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let (status, _) = get(&allow(&s).await).await;
    assert_eq!(status, 502);
    assert_eq!(
        end_of(&mut rx).await,
        failed("as.test answered invalid_grant")
    );
    assert_eq!(e.mock.mcp_oauth_counts().registrations, registered);
    let kept = stored(e.dir.path(), "s").unwrap();
    assert_eq!(kept.access, first.access);
    assert!(one(&e.app, "s").await.has_token);
    e.app.shutdown().await.unwrap();
}

/// Review Focus 4 (preflight F11): with the agent stopped, the sign-in completes and stores in
/// the data directory, and nothing boots. Task 9 extends this: after `start_agent` the server
/// reaches `connected` (its `mcp_config` entry carries the sign-in's placeholder header).
#[tokio::test(flavor = "multi_thread")]
async fn sign_in_without_runtime() {
    let e = env_with(true, |_| {}).await;
    add(&e.app, "s", "oauth").await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    assert_eq!(e.app.status(), AppStatus::Paused);
    let o = stored(e.dir.path(), "s").expect("a sign-in");
    assert!(o.access.starts_with("mcp-access-"));
    assert_eq!(
        auth_of(e.dir.path(), "s"),
        Some(McpAuth::OAuth { client_id: None })
    );
    let shown = one(&e.app, "s").await;
    assert_eq!(
        (
            shown.state.as_str(),
            shown.has_token,
            shown.auth_host.as_deref()
        ),
        ("stopped", true, Some("as.test"))
    );
    // Preflight F11: once the agent starts, `mcp_config` lists the server with its placeholder
    // header, egress puts the access token in its place, and the server connects.
    assert_eq!(run_agent(&e.app).await, AppStatus::Running);
    let s = in_state(&e.app, "s", "connected").await;
    assert_eq!(s.sign_in_need, None);
    e.app.shutdown().await.unwrap();
}

/// Plan Task 8: nothing Settings, the sign-in's states, the audit or the logs show holds a token,
/// a code or the sign-in's `state`. Extends 2h's scan to MCP.
#[tokio::test(flavor = "multi_thread")]
async fn no_token_exposure() {
    capture_logs();
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    let mut seen: Vec<String> = Vec::new();
    let s = start(&e.app, "s").await;
    let state = param(&s.url, "state").unwrap();
    seen.push(format!("{s:?}"));
    seen.push(format!("{:?}", UiSignIn::from(s.clone())));
    let states = collect(e.app.watch_sign_in(&s.id).unwrap());
    let href = allow(&s).await;
    let code = param(&href, "code").unwrap();
    assert!(code.starts_with("mcp-code-"), "{href}");
    get(&href).await;
    for st in within("states", states).await.unwrap() {
        seen.push(format!("{st:?}"));
    }
    seen.push(format!("{:?}", e.app.mcp_servers().await.unwrap()));
    seen.push(format!("{:?}", e.app.watch_inbox().borrow()));
    e.app.shutdown().await.unwrap();
    let (rows, texts) = audit(e.dir.path());
    assert_eq!(rows.len(), 2, "{rows:?}");
    seen.extend(texts);
    seen.extend(LOGS.lock().unwrap().iter().cloned());
    let o = stored(e.dir.path(), "s").unwrap();
    let verifier = e.mock.mcp_oauth_counts().last_code_verifier.unwrap();
    assert!(verifier.len() >= 43, "a PKCE verifier");
    for text in &seen {
        for needle in [
            verifier.as_str(),
            "mcp-access-",
            "mcp-refresh-",
            "mcp-code-",
            code.as_str(),
            state.as_str(),
            o.access.as_str(),
            o.refresh.as_str(),
        ] {
            assert!(!text.contains(needle), "{needle} in {text}");
        }
    }
}

/// Preflight F5 (Review Focus 2) at the App level: changing a signed-in server's kind or client
/// id in the sheet deletes its sign-in and bumps its generation; a description edit keeps it.
#[tokio::test(flavor = "multi_thread")]
async fn kind_change_deletes_credential() {
    let e = env().await;
    add(&e.app, "s", "oauth").await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    let mut edit = input("s", "oauth");
    edit.original_name = Some("s".into());
    edit.description = "Docs".into();
    let g = e.mcp.generation("s");
    within("save", e.app.save_mcp_server(edit.clone()))
        .await
        .unwrap();
    assert!(
        stored(e.dir.path(), "s").is_some(),
        "a description edit keeps it"
    );
    assert_eq!(e.mcp.generation("s"), g);

    for (kind, client_id) in [
        ("oauth", Some("pidroid-mcp-preset")),
        ("token", None),
        ("none", None),
    ] {
        if stored(e.dir.path(), "s").is_none() {
            let mut back = edit.clone();
            back.auth_kind = "oauth".into();
            within("save", e.app.save_mcp_server(back)).await.unwrap();
            assert_eq!(sign_in(&e.app, "s").await, done("s"));
        }
        let g = e.mcp.generation("s");
        let mut change = edit.clone();
        change.auth_kind = kind.into();
        change.client_id = client_id.map(Into::into);
        within("save", e.app.save_mcp_server(change)).await.unwrap();
        assert!(stored(e.dir.path(), "s").is_none(), "{kind} {client_id:?}");
        assert!(e.mcp.generation("s") > g, "{kind} {client_id:?}");
        assert!(!one(&e.app, "s").await.has_token);
    }
    e.app.shutdown().await.unwrap();
}

/// Preflight F30: the exchange gets its own client, so a browser step longer than discovery's
/// budget still exchanges.
#[tokio::test(flavor = "multi_thread")]
async fn exchange_after_budget() {
    let e = env_with(false, |cfg| {
        cfg.debug_mcp_timeouts = Some((Duration::from_millis(500), Duration::from_secs(1)));
    })
    .await;
    add(&e.app, "s", "oauth").await;
    let s = start(&e.app, "s").await;
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let href = allow(&s).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (status, _) = get(&href).await;
    assert_eq!(status, 200);
    assert_eq!(end_of(&mut rx).await, done("s"));
    e.app.shutdown().await.unwrap();
}

/// A server that does not sign in (a token server, an unknown name) cannot start one; a
/// discovery failure is the design's Copy text.
#[tokio::test(flavor = "multi_thread")]
async fn start_refusals() {
    let e = env().await;
    add(&e.app, "t", "token").await;
    assert!(text(e.app.start_mcp_sign_in("t").await).contains("t does not sign in"));
    assert!(text(e.app.start_mcp_sign_in("nope").await).contains("No server is named nope"));
    e.mock.configure_mcp_oauth(McpOAuthConfig {
        dcr: false,
        ..McpOAuthConfig::default()
    });
    add(&e.app, "s", "oauth").await;
    assert_eq!(
        text(e.app.start_mcp_sign_in("s").await),
        "Sign-in failed: s does not let PiDroid register. Enter a client ID in the server's settings."
    );
    e.app.shutdown().await.unwrap();
}

/// An `auth: null` server at the mock's protected resource, connected by a running agent: its
/// 401 challenge (with `scope="mcp.admin"`) is recorded, and the server needs a sign-in.
async fn challenged_env() -> Env {
    let e = env().await;
    e.mock.configure_mcp_oauth(McpOAuthConfig {
        challenge_scope: Some("mcp.admin".into()),
        ..McpOAuthConfig::default()
    });
    add(&e.app, "s", "none").await;
    assert_eq!(run_agent(&e.app).await, AppStatus::Running);
    let shown = in_state(&e.app, "s", "sign-in-needed").await;
    assert_eq!(shown.sign_in_need.as_deref(), Some("sign-in"));
    let rec = e.mcp.challenge("s").expect("the 401 recorded");
    assert_eq!(rec.challenge.scope.as_deref(), Some("mcp.admin"));
    assert_eq!(
        e.mcp.auth_state("s"),
        Some(McpAuthState::NeedsSignIn(McpNeed::SignIn))
    );
    e
}

/// Plan Task 9: a recorded challenge's scope is what the sign-in asks for (design discovery 6).
#[tokio::test(flavor = "multi_thread")]
async fn challenge_scope_used() {
    let e = challenged_env().await;
    let s = start(&e.app, "s").await;
    assert_eq!(
        param(&s.url, "scope").as_deref(),
        Some("mcp.admin offline_access")
    );
    e.app.cancel_sign_in(&s.id, false);
    e.app.shutdown().await.unwrap();
}

/// Plan Task 9 (P12): signing in dismisses the server's `McpSignInNeeded` notice; the server is
/// signed in, listed again and connects.
#[tokio::test(flavor = "multi_thread")]
async fn sign_in_dismisses_notice() {
    let e = challenged_env().await;
    within("the notice", async {
        while sign_in_notices(&e.app, "s").await != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    assert_eq!(sign_in_notices(&e.app, "s").await, 0);
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    assert_eq!(e.mcp.challenge("s"), None);
    let shown = in_state(&e.app, "s", "connected").await;
    assert_eq!(
        (shown.auth_kind.as_str(), shown.sign_in_need),
        ("oauth", None)
    );
    e.app.shutdown().await.unwrap();
}

/// Review I1 (fix round 1): a sign-in of an `auth: null` server gives `McpState` the server's
/// new kind (`oauth`) before its new generation. A 401 recorded right after the bump, under the
/// new generation (a connect retry in flight), is an `oauth` server's: the server stays
/// `SignedIn` and is not left out of `mcp_config`. The hook records it deterministically at
/// that point.
#[tokio::test(flavor = "multi_thread")]
async fn kind_set_before_bump() {
    use pidroid_core::mcp::oauth::rules::Challenge;
    use pidroid_core::mcp::RecordedChallenge;
    use std::sync::atomic::{AtomicU32, Ordering};
    let e = env().await;
    add(&e.app, "s", "none").await;
    let state = Arc::downgrade(&e.mcp);
    let fired = Arc::new(AtomicU32::new(0));
    let count = fired.clone();
    e.mcp
        .debug_after_bump_auth(Some(Arc::new(move |server: &str| {
            let Some(state) = state.upgrade() else { return };
            count.fetch_add(1, Ordering::SeqCst);
            state.record_challenge(
                server,
                RecordedChallenge {
                    status: 401,
                    challenge: Challenge {
                        bearer: true,
                        ..Challenge::default()
                    },
                    token_hash: None,
                    generation: state.generation(server),
                    at_ms: 1,
                },
            );
        })));
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    e.mcp.debug_after_bump_auth(None);
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    assert!(e.mcp.challenge("s").is_some(), "the 401 was recorded");
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    let shown = one(&e.app, "s").await;
    assert_eq!(
        (shown.auth_kind.as_str(), shown.sign_in_need),
        ("oauth", None)
    );
    e.app.shutdown().await.unwrap();
}
