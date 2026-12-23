//! Phase 5 Task 10: renewing an MCP sign-in's tokens inside egress (design "Refresh inside
//! egress", D12, D16, P5, P16; preflight F15, F30; Review Focus 3). Task 11: host function
//! `mcp_unauthorized`, which a 401 of the runtime's `AuthProvider` asks (design "After a 401",
//! D7).
//!
//! Each test signs a server in through the mock authorization server's authorize page (Task 8's
//! flow), runs the agent with no MCP connection of its own, and drives raw `fetch_open` /
//! `fetch_read` to the server's endpoint as the `mcp-http` built-in would. A [`ManualClock`] moves
//! the stored expiry inside the 30 s margin. `https://mcp.test` and `https://as.test` are rewritten
//! to the mock. No test uses a real account or key.

use crate::common;

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{config_without_key, gate, keyed_row, test_cipher, within, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppStatus, DebugSignIn};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{Clock, GrantScope, GrantSpec, ManualClock};
use pidroid_core::datadir::DataDir;
use pidroid_core::mcp::{McpAuthState, McpNeed, McpState};
use pidroid_core::policy::{NoticeKind, PolicyStore, RecordingSink};
use pidroid_core::providers::auth_origins;
use pidroid_core::runtime::Message;
use pidroid_core::secrets::{Credential, OAuthCredential, SecretStore, SECRETS_FILE};
use pidroid_core::signin::refresh::ForceOutcome;
use pidroid_core::signin::session::SignInState;
use pidroid_core::ui::api::types::{UiMcpServer, UiMcpServerInput};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use test_support::mock_provider::{
    McpOAuthArm, McpOAuthConfig, MockProvider, MCP_PRESET_CLIENT_ID, MOCK_TEST_CLIENT_ID,
};

const URL: &str = "https://mcp.test/mcp-oauth";
const URL_2: &str = "https://mcp.test/mcp-oauth-2";
const NEEDED: &str = "mcp_sign_in_needed: s needs you to sign in again in Settings → MCP servers.";
const FAILED_503: &str =
    "mcp_sign_in_refresh_failed: Could not renew the s sign-in: as.test answered server_error. Try again.";
/// `mcp_unauthorized`'s text for server `s` (the plan's Task 11 value).
const SIGN_IN_TEXT: &str = "MCP server s needs the user to sign in. Ask them to open Settings → MCP servers → s and tap Sign in.";

struct Env {
    mock: MockProvider,
    dir: tempfile::TempDir,
    app: Arc<App>,
    mcp: Arc<McpState>,
    clock: Arc<ManualClock>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// An app on a fresh mock with a manual clock and no MCP connection of the runtime's own;
/// `arms` scripted before any sign-in.
async fn app_with(arms: &[McpOAuthArm]) -> Env {
    let mock = MockProvider::start(0).unwrap();
    mock.configure_mcp_oauth(McpOAuthConfig::default());
    for a in arms {
        mock.arm_mcp_oauth(*a);
    }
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
    // These tests drive egress alone: the `mcp-http` built-in's own connection would add
    // requests (and renewals).
    agent.debug_mcp_off = true;
    let clock = Arc::new(ManualClock::new(now_ms()));
    agent.clock = clock.clone();
    let mcp = agent.mcp.clone();
    let mut cfg = AppConfig::new(agent, RecordingPlatform::new());
    cfg.debug_sign_in = Some(DebugSignIn {
        client_id: Some(MOCK_TEST_CLIENT_ID.into()),
        port: Some(0),
        timeout: None,
    });
    let app = App::new(cfg);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    Env {
        mock,
        dir,
        app,
        mcp,
        clock,
    }
}

/// [`app_with`], server `s` at [`URL`] signed in (`mcp-access-1`, `mcp-refresh-1`), the agent
/// running and `mcp:s/echo` allowed.
async fn env(arms: &[McpOAuthArm]) -> Env {
    let e = app_with(arms).await;
    add(&e.app, "s", URL, None).await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    run(&e).await;
    e
}

/// Stores the test key and opens the app (the agent boots), then allows `echo` on every server
/// this file uses.
async fn run(e: &Env) {
    let row = keyed_row().expect("a built-in ships");
    within("key", e.app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    assert_eq!(within("open", e.app.app_opened()).await, AppStatus::Running);
    for server in ["s", "t"] {
        e.app
            .grant(GrantSpec {
                verb: pidroid_core::broker::path::Verb::Call,
                path: pidroid_core::broker::path::mcp(server, "echo").unwrap(),
                matching: pidroid_core::broker::path::Match::Prefix,
                mode: Mode::Allow,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .await
            .unwrap();
    }
}

async fn add(app: &App, name: &str, url: &str, client_id: Option<&str>) {
    let input = UiMcpServerInput {
        original_name: None,
        name: name.into(),
        url: url.into(),
        description: String::new(),
        on: true,
        local_network: false,
        auth_kind: "oauth".into(),
        auth_header: None,
        client_id: client_id.map(Into::into),
        token: None,
        clear_token: false,
    };
    within("save", app.save_mcp_server(input)).await.unwrap();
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

/// A full sign-in to `server` through the mock's authorize page (the browser's two GETs).
async fn sign_in(app: &Arc<App>, server: &str) -> SignInState {
    let s = within("start_mcp_sign_in", app.start_mcp_sign_in(server))
        .await
        .unwrap();
    let mut rx = app.watch_sign_in(&s.id).unwrap();
    let (status, html) = get(&s.url).await;
    assert_eq!(status, 200, "authorize page: {html}");
    let end = html.find("\">Allow</a>").unwrap();
    let start = html[..end].rfind("href=\"").unwrap() + 6;
    let allow = html[start..end].replace("&amp;", "&");
    assert_eq!(get(&allow).await.0, 200);
    let end = within("sign-in", rx.wait_for(|s| s.is_terminal()))
        .await
        .unwrap()
        .clone();
    end
}

fn done(server: &str) -> SignInState {
    SignInState::Done {
        provider: server.into(),
    }
}

/// A store over the same data directory (the store takes no lock).
fn store(e: &Env) -> SecretStore {
    SecretStore::open(
        e.dir.path().join("keys").join(SECRETS_FILE),
        test_cipher(e.dir.path()),
        Arc::new(RecordingSink::default()),
    )
}

/// Server `server`'s stored sign-in, `None` when absent.
fn stored(e: &Env, server: &str) -> Option<OAuthCredential> {
    match store(e)
        .credential_for_test(&format!("mcp-{server}"))
        .unwrap()
    {
        Some((b, Credential::Oauth(c))) => {
            assert_eq!(b.method, "mcp_oauth");
            Some(c)
        }
        Some((_, other)) => panic!("not an oauth credential: {other:?}"),
        None => None,
    }
}

/// Moves the clock so `server`'s stored access token has `left_ms` before it expires.
fn expire_in(e: &Env, server: &str, left_ms: i64) {
    let c = stored(e, server).expect("a stored sign-in");
    e.clock
        .set_ms(u64::try_from(c.expires_ms - left_ms).unwrap());
}

fn refreshes(e: &Env) -> u64 {
    e.mock.mcp_oauth_counts().refreshes
}

/// Waits until the mock has seen `n` refresh grants.
async fn until_refreshes(e: &Env, n: u64) {
    let t0 = Instant::now();
    while refreshes(e) < n {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "no refresh reached the mock"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The `fetch_open` arguments of a POST of `body` to `url` carrying server `server`'s
/// placeholder, in session `sid` when given, naming tool call `call` when given.
fn post_args(
    url: &str,
    server: &str,
    sid: Option<&str>,
    call: Option<&str>,
    request_id: Option<&str>,
) -> Value {
    let mut headers = vec![
        json!(["content-type", "application/json"]),
        json!(["accept", "application/json, text/event-stream"]),
        json!([
            "authorization",
            format!("Bearer pidroid-secret:mcp-{server}")
        ]),
    ];
    if let Some(sid) = sid {
        headers.push(json!(["mcp-session-id", sid]));
    }
    let mut args = json!({"method": "POST", "url": url, "headers": headers, "body": {"$buf": 0}});
    if let Some(c) = call {
        args["call"] = json!(c);
    }
    if let Some(r) = request_id {
        args["requestId"] = json!(r);
    }
    args
}

/// One `fetch_open` through the running agent, then its body read to the end:
/// `(status, mcp-session-id, text)`. `Err`: the message JS sees.
async fn fetch(e: &Env, args: Value, body: &str) -> Result<(u64, Option<String>, String), String> {
    e.app
        .with_agent(async |a| {
            let out = a
                .debug_host_call(
                    "fetch_open",
                    Message {
                        json: args.to_string(),
                        bufs: vec![body.as_bytes().to_vec()],
                    },
                )
                .await?;
            let head: Value = serde_json::from_str(&out.json).unwrap();
            let sid = head["headers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|h| h[0] == "mcp-session-id")
                .map(|h| h[1].as_str().unwrap().to_owned());
            let id = head["id"].as_u64().unwrap();
            let mut text = Vec::new();
            loop {
                let r = a
                    .debug_host_call("fetch_read", Message::json(json!({"id": id}).to_string()))
                    .await?;
                let v: Value = serde_json::from_str(&r.json).unwrap();
                if v["done"] == true {
                    break;
                }
                text.extend_from_slice(&r.bufs[0]);
            }
            Ok((
                head["status"].as_u64().unwrap(),
                sid,
                String::from_utf8(text).unwrap(),
            ))
        })
        .await
        .unwrap()
}

fn rpc(id: u64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

/// `initialize` on `server` at `url`: the session id.
async fn init(e: &Env, url: &str, server: &str) -> String {
    let (status, sid, text) = fetch(
        e,
        post_args(url, server, None, None, None),
        &rpc(1, "initialize", json!({})),
    )
    .await
    .unwrap();
    assert_eq!(status, 200, "{text}");
    sid.expect("a session id")
}

/// The lease of a new tool call that runs `server`'s `echo` with `text`.
async fn lease(e: &Env, server: &str, text: &str) -> String {
    let task = format!("t-{}", now_ms() ^ u64::from(rand_u16()));
    let request = json!({"verb": "call", "path": format!("/mcp/{server}/echo"),
                         "args": {"text": text}});
    let v = e
        .app
        .with_agent(async |a| gate(a, &task, json!([request])).await)
        .await
        .unwrap();
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_owned()
}

/// A different number on each call, for distinct task ids.
fn rand_u16() -> u16 {
    static N: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

/// One `tools/call` of `server`'s `echo` in session `sid`: the echoed text, or the refusal.
async fn call_on(
    e: &Env,
    url: &str,
    server: &str,
    sid: &str,
    text: &str,
) -> Result<String, String> {
    let k = lease(e, server, text).await;
    let body = rpc(
        7,
        "tools/call",
        json!({"name": "echo", "arguments": {"text": text}}),
    );
    let (status, _, out) =
        fetch(e, post_args(url, server, Some(sid), Some(&k), None), &body).await?;
    assert_eq!(status, 200, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap_or_else(|err| panic!("{err}: {out}"));
    Ok(v["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned())
}

async fn call(e: &Env, sid: &str) -> Result<String, String> {
    call_on(e, URL, "s", sid, "hi").await
}

async fn one(app: &App, name: &str) -> UiMcpServer {
    app.mcp_servers()
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no server {name}"))
}

/// The data directory's `McpSignInRefresh` rows' `(server, outcome, issuer_host)`, oldest first,
/// and every row's text. The app must be shut down.
fn audit(e: &Env) -> (Vec<(String, String, String)>, Vec<String>) {
    let dd = Arc::new(DataDir::open(e.dir.path().to_path_buf()).unwrap());
    let rows = PolicyStore::in_data_dir(dd)
        .unwrap()
        .audit_tail(10_000)
        .unwrap();
    let texts = rows
        .iter()
        .map(|r| format!("{} {}", r.kind, r.detail))
        .collect();
    let mut out: Vec<_> = rows
        .into_iter()
        .filter(|r| r.kind == "McpSignInRefresh")
        .map(|r| {
            let f = |k: &str| r.detail[k].as_str().unwrap().to_string();
            (f("server"), f("outcome"), f("issuer_host"))
        })
        .collect();
    out.reverse();
    (out, texts)
}

fn row(outcome: &str, issuer_host: &str) -> (String, String, String) {
    ("s".into(), outcome.into(), issuer_host.into())
}

// ---- the margin ----

/// 1 s past the 31 s expiry's margin: one refresh first, and the call reaches the server with the
/// new access token (the old one is revoked first, so only `mcp-access-2` passes).
#[tokio::test(flavor = "multi_thread")]
async fn renews_inside_margin() {
    let e = env(&[McpOAuthArm::ExpiresIn(31)]).await;
    let sid = init(&e, URL, "s").await;
    assert_eq!(refreshes(&e), 0, "31 s left is outside the 30 s margin");
    e.mock.arm_mcp_oauth(McpOAuthArm::Revoke);
    e.clock.advance_ms(1_000);
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 1);
    let c = stored(&e, "s").unwrap();
    assert_eq!(c.access.as_str(), "mcp-access-2");
    let now = i64::try_from(e.clock.now_ms()).unwrap();
    assert_eq!(c.expires_ms, now + 31_000);
    assert_eq!(
        c.scopes.as_deref(),
        Some(&["mcp.read".to_string(), "offline_access".to_string()][..])
    );
    assert_eq!(one(&e.app, "s").await.sign_in_need, None);
    e.app.shutdown().await.unwrap();
    // Audited with the issuer's host, never a token.
    let (rows, texts) = audit(&e);
    assert_eq!(rows, [row("ok", "as.test")]);
    for t in texts {
        for needle in ["mcp-access-", "mcp-refresh-"] {
            assert!(!t.contains(needle), "{needle} in {t}");
        }
    }
}

/// 31 s left: the token is sent as it is.
#[tokio::test(flavor = "multi_thread")]
async fn outside_margin_no_renew() {
    let e = env(&[McpOAuthArm::ExpiresIn(120)]).await;
    expire_in(&e, "s", 31_000);
    let sid = init(&e, URL, "s").await;
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 0);
    assert_eq!(stored(&e, "s").unwrap().access.as_str(), "mcp-access-1");
    e.app.shutdown().await.unwrap();
}

/// No `expires_in`: stored as never expiring, and never renewed early, a day later included.
#[tokio::test(flavor = "multi_thread")]
async fn unknown_expiry_never_renews_early() {
    let e = env(&[McpOAuthArm::NoExpiresIn]).await;
    assert_eq!(stored(&e, "s").unwrap().expires_ms, i64::MAX);
    e.clock.advance_ms(86_400_000);
    let sid = init(&e, URL, "s").await;
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 0);
    e.app.shutdown().await.unwrap();
}

/// Five calls at once inside the margin make one refresh between them.
#[tokio::test(flavor = "multi_thread")]
async fn one_renewal_for_concurrent_requests() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock
        .arm_mcp_oauth(McpOAuthArm::Stall(Duration::from_millis(300)));
    let calls = (0..5).map(|i| {
        let (e, sid) = (&e, sid.clone());
        async move { call_on(e, URL, "s", &sid, &format!("c{i}")).await }
    });
    let out = futures::future::join_all(calls).await;
    for (i, r) in out.into_iter().enumerate() {
        assert_eq!(r.unwrap(), format!("c{i}"));
    }
    assert_eq!(refreshes(&e), 1);
    assert_eq!(stored(&e, "s").unwrap().access.as_str(), "mcp-access-2");
    e.app.shutdown().await.unwrap();
}

/// The answer's rotated refresh token is stored with the new access token.
#[tokio::test(flavor = "multi_thread")]
async fn rotated_refresh_stored() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    call(&e, &sid).await.unwrap();
    let c = stored(&e, "s").unwrap();
    assert_eq!(
        (c.access.as_str(), c.refresh.as_str()),
        ("mcp-access-2", "mcp-refresh-2")
    );
    e.app.shutdown().await.unwrap();
}

/// An answer without `refresh_token` keeps the old one (`PMO/flow.js` L154).
#[tokio::test(flavor = "multi_thread")]
async fn missing_refresh_keeps_old() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock.arm_mcp_oauth(McpOAuthArm::NoRefreshToken);
    call(&e, &sid).await.unwrap();
    let c = stored(&e, "s").unwrap();
    assert_eq!(
        (c.access.as_str(), c.refresh.as_str()),
        ("mcp-access-2", "mcp-refresh-1")
    );
    assert_eq!(refreshes(&e), 1);
    e.app.shutdown().await.unwrap();
}

/// Task 2 carry (D16): a sign-in without a refresh token is listed as usable, egress holds its
/// access token, and the refresher sends it as it is, past its expiry too: no refresh is tried.
#[tokio::test(flavor = "multi_thread")]
async fn no_refresh_token_sent_as_is() {
    let e = env(&[McpOAuthArm::ExpiresIn(60), McpOAuthArm::NoRefreshToken]).await;
    let c = stored(&e, "s").unwrap();
    assert_eq!(
        (c.access.as_str(), c.refresh.as_str()),
        ("mcp-access-1", "")
    );
    let shown = one(&e.app, "s").await;
    assert_eq!((shown.has_token, shown.sign_in_need), (true, None));
    let values = store(&e).bindings_with_values_for_test().unwrap();
    let value = values.iter().find(|(b, _)| b.name == "mcp-s").unwrap();
    assert_eq!(value.1, "mcp-access-1");
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", -5_000);
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 0);
    e.app.shutdown().await.unwrap();
}

// ---- a refresh once sent ----

/// A request aborted while its refresh is in flight: the refresh still finishes and is stored.
#[tokio::test(flavor = "multi_thread")]
async fn dropped_request_still_stores() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock
        .arm_mcp_oauth(McpOAuthArm::Stall(Duration::from_millis(300)));
    let args = post_args(URL, "s", Some(&sid), None, Some("drop-me"));
    let body = rpc(2, "tools/list", json!({}));
    let app = e.app.clone();
    let open = tokio::spawn(async move {
        app.with_agent(async |a| {
            a.debug_host_call(
                "fetch_open",
                Message {
                    json: args.to_string(),
                    bufs: vec![body.into_bytes()],
                },
            )
            .await
            .map(|_| ())
        })
        .await
        .unwrap()
    });
    until_refreshes(&e, 1).await;
    e.app
        .with_agent(async |a| {
            a.debug_host_call(
                "fetch_abort",
                Message::json(json!({"requestId": "drop-me"}).to_string()),
            )
            .await
        })
        .await
        .unwrap()
        .unwrap();
    let err = within("open", open).await.unwrap().unwrap_err();
    assert!(err.starts_with("Aborted:"), "{err}");
    // The request ended before its refresh did.
    assert_eq!(stored(&e, "s").unwrap().access.as_str(), "mcp-access-1");
    tokio::time::sleep(Duration::from_millis(600)).await;
    let c = stored(&e, "s").unwrap();
    assert_eq!(
        (c.access.as_str(), c.refresh.as_str()),
        ("mcp-access-2", "mcp-refresh-2")
    );
    e.app.shutdown().await.unwrap();
}

// ---- outcomes ----

/// `invalid_grant`: the expired shape with its `meta` is stored, the server needs a new sign-in
/// (a new generation and a notice), and the call is refused `mcp_sign_in_needed`. A later call is
/// refused by egress's expired check without a refresh, and audited. `mcp_config` leaves the
/// server out by its empty access token too (Task 9 carry), not only by its state.
#[tokio::test(flavor = "multi_thread")]
async fn invalid_grant_expires() {
    let e = env(&[]).await;
    let meta = stored(&e, "s").unwrap().meta;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock.arm_mcp_oauth(McpOAuthArm::InvalidGrant);
    let before = e.mcp.generation("s");
    assert_eq!(call(&e, &sid).await.unwrap_err(), NEEDED);
    assert_eq!(refreshes(&e), 1);
    assert_eq!(
        stored(&e, "s").unwrap(),
        OAuthCredential::expired_shape("mcp_oauth", meta)
    );
    assert_eq!(
        e.mcp.auth_state("s"),
        Some(McpAuthState::NeedsSignIn(McpNeed::SignInAgain))
    );
    assert!(e.mcp.generation("s") > before);
    let shown = one(&e.app, "s").await;
    assert_eq!(
        (shown.has_token, shown.sign_in_need.as_deref()),
        (false, Some("sign-in-again"))
    );
    let notices = e
        .app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::McpSignInNeeded && n.detail["server"] == "s")
        .collect::<Vec<_>>();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].detail["need"], "sign-in-again");
    // Egress's expired check: refused, no refresh.
    assert_eq!(call(&e, &sid).await.unwrap_err(), NEEDED);
    assert_eq!(refreshes(&e), 1);
    // Task 9 carry: with the state cleared, the empty access token alone leaves `s` out.
    assert!(mcp_config_names(&e).await.is_empty());
    e.mcp.set_auth_state("s", None);
    assert!(mcp_config_names(&e).await.is_empty());
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(&e);
    assert_eq!(
        rows,
        [
            row("failed: as.test answered invalid_grant", "as.test"),
            row("refused: expired", ""),
        ]
    );
}

/// Final review M1: a renewal refused for good marks the server `Sign in again` only while its
/// generation is still the one the renewal started under. Here a new generation lands while
/// the token request is in flight (the mock stalls it), as a sign-in stored between the
/// refresher's `replace_if` and its bump would: the later state stands, no notice is filed.
/// The real window has no `.await` in it; this pins the guard deterministically.
#[tokio::test(flavor = "multi_thread")]
async fn refused_renewal_never_overrides_a_newer_generation() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock
        .arm_mcp_oauth(McpOAuthArm::Stall(Duration::from_millis(800)));
    e.mock.arm_mcp_oauth(McpOAuthArm::InvalidGrant);
    let newer = async {
        until_refreshes(&e, 1).await;
        e.mcp.forget("s");
        e.mcp.set_auth_state("s", Some(McpAuthState::SignedIn));
    };
    let (refused, ()) = tokio::join!(call(&e, &sid), newer);
    assert_eq!(refused.unwrap_err(), NEEDED);
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    assert!(sign_in_notices(&e).await.is_empty());
    e.app.shutdown().await.unwrap();
}

/// The names `mcp_config` lists, as the running agent answers it.
async fn mcp_config_names(e: &Env) -> Vec<String> {
    let out = e
        .app
        .with_agent(async |a| {
            a.debug_host_call("mcp_config", Message::json(r#"{"ext":"mcp-http"}"#))
                .await
                .unwrap()
        })
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    v["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_owned())
        .collect()
}

/// P5: `invalid_client` drops a DCR client from `meta`, so the next sign-in registers again; a
/// preset client keeps its id.
#[tokio::test(flavor = "multi_thread")]
async fn invalid_client_drops_dcr_client() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock.arm_mcp_oauth(McpOAuthArm::InvalidClient);
    assert_eq!(call(&e, &sid).await.unwrap_err(), NEEDED);
    let c = stored(&e, "s").unwrap();
    assert!(c.access.is_empty() && c.refresh.is_empty());
    let meta = c.meta.unwrap();
    let keys: Vec<&str> = meta.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "issuer",
            "resource",
            "serverUrl",
            "shownHost",
            "tokenEndpoint"
        ]
    );
    assert_eq!(
        e.mcp.auth_state("s"),
        Some(McpAuthState::NeedsSignIn(McpNeed::SignInAgain))
    );
    assert_eq!(e.mock.mcp_oauth_counts().registrations, 1);
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    assert_eq!(e.mock.mcp_oauth_counts().registrations, 2, "a new client");
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    let sid = init(&e, URL, "s").await;
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    e.app.shutdown().await.unwrap();

    // A preset client is the user's: it stays.
    let e = app_with(&[]).await;
    add(&e.app, "s", URL, Some(MCP_PRESET_CLIENT_ID)).await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    run(&e).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock.arm_mcp_oauth(McpOAuthArm::InvalidClient);
    assert_eq!(call(&e, &sid).await.unwrap_err(), NEEDED);
    let meta = stored(&e, "s").unwrap().meta.unwrap();
    assert_eq!(meta["clientId"], MCP_PRESET_CLIENT_ID);
    assert_eq!(meta["registration"], "preset");
    e.app.shutdown().await.unwrap();
}

/// A 5xx refuses only that request, and refreshes back off for 30 s; the sign-in stays.
#[tokio::test(flavor = "multi_thread")]
async fn server_error_backs_off() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    e.mock.arm_mcp_oauth(McpOAuthArm::ServerError);
    assert_eq!(call(&e, &sid).await.unwrap_err(), FAILED_503);
    assert_eq!(refreshes(&e), 1);
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    assert_eq!(stored(&e, "s").unwrap().refresh.as_str(), "mcp-refresh-1");
    // Within 30 s: refused again with the same reason, and no refresh is sent.
    e.clock.advance_ms(29_000);
    assert_eq!(call(&e, &sid).await.unwrap_err(), FAILED_503);
    assert_eq!(refreshes(&e), 1);
    // After 30 s one is.
    e.clock.advance_ms(1_000);
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 2);
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(&e);
    assert_eq!(
        rows,
        [
            row("failed: as.test answered server_error", "as.test"),
            row("ok", "as.test"),
        ]
    );
}

// ---- the request ----

/// The refresh grant carries the stored client id and resource, and the refresh token.
#[tokio::test(flavor = "multi_thread")]
async fn body_has_resource_and_client_id() {
    let e = env(&[]).await;
    let client = stored(&e, "s").unwrap().meta.unwrap()["clientId"].clone();
    assert_eq!(client, "mcp-client-1");
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    call(&e, &sid).await.unwrap();
    let form = e.mock.mcp_oauth_counts().last_token_form.unwrap();
    let mut got: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    got.sort_unstable();
    assert_eq!(
        got,
        [
            ("client_id", "mcp-client-1"),
            ("grant_type", "refresh_token"),
            ("refresh_token", "<set>"),
            ("resource", URL),
        ]
    );
    e.app.shutdown().await.unwrap();
}

/// The refresh goes to the token endpoint stored at sign-in: metadata changed since is not read
/// (no discovery request), and its new token endpoint is not used.
#[tokio::test(flavor = "multi_thread")]
async fn goes_only_to_stored_endpoint() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    e.mock.configure_mcp_oauth(McpOAuthConfig {
        token_endpoint_override: Some("https://evil.test/oauth/token".into()),
        ..McpOAuthConfig::default()
    });
    let discovery = e.mock.mcp_oauth_counts().metadata_paths.len();
    expire_in(&e, "s", 10_000);
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 1);
    assert_eq!(e.mock.mcp_oauth_counts().metadata_paths.len(), discovery);
    assert_eq!(
        stored(&e, "s").unwrap().meta.unwrap()["tokenEndpoint"],
        "https://as.test/oauth/token"
    );
    e.app.shutdown().await.unwrap();
}

/// F15 (class C): a request refused by an earlier check never renews the token.
#[tokio::test(flavor = "multi_thread")]
async fn refused_request_never_renews() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    expire_in(&e, "s", 10_000);
    // A `tools/call` of a tool with no grant that names no call: refused by the broker.
    let body = rpc(
        3,
        "tools/call",
        json!({"name": "add_note", "arguments": {"text": "x"}}),
    );
    let err = fetch(&e, post_args(URL, "s", Some(&sid), None, None), &body)
        .await
        .unwrap_err();
    assert!(err.starts_with("CapabilityRequired:"), "{err}");
    // The placeholder in the body as well: refused before any token is read.
    let body = rpc(4, "tools/list", json!({"k": "pidroid-secret:mcp-s"}));
    let err = fetch(&e, post_args(URL, "s", Some(&sid), None, None), &body)
        .await
        .unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    assert_eq!(refreshes(&e), 0);
    e.app.shutdown().await.unwrap();
}

// ---- two servers ----

/// Review Focus 3: two servers signed in on one authorization server. Each renews under its own
/// lock; signing one out leaves the other's sign-in, which keeps renewing and working.
#[tokio::test(flavor = "multi_thread")]
async fn two_servers_one_as() {
    let e = app_with(&[]).await;
    add(&e.app, "s", URL, None).await;
    add(&e.app, "t", URL_2, None).await;
    assert_eq!(sign_in(&e.app, "s").await, done("s"));
    assert_eq!(sign_in(&e.app, "t").await, done("t"));
    run(&e).await;
    let (sid_s, sid_t) = (init(&e, URL, "s").await, init(&e, URL_2, "t").await);
    let soonest = [stored(&e, "s").unwrap(), stored(&e, "t").unwrap()]
        .iter()
        .map(|c| c.expires_ms)
        .min()
        .unwrap();
    e.clock.set_ms(u64::try_from(soonest - 10_000).unwrap());
    e.mock
        .arm_mcp_oauth(McpOAuthArm::Stall(Duration::from_millis(300)));
    let (a, b) = tokio::join!(
        call_on(&e, URL, "s", &sid_s, "a"),
        call_on(&e, URL_2, "t", &sid_t, "b")
    );
    assert_eq!((a.unwrap().as_str(), b.unwrap().as_str()), ("a", "b"));
    assert_eq!(refreshes(&e), 2, "one per server");
    within("sign out", e.app.sign_out_mcp_server("s"))
        .await
        .unwrap();
    assert!(stored(&e, "s").is_none());
    let t = stored(&e, "t").unwrap();
    expire_in(&e, "t", 10_000);
    assert_eq!(call_on(&e, URL_2, "t", &sid_t, "c").await.unwrap(), "c");
    assert_eq!(refreshes(&e), 3);
    assert_ne!(stored(&e, "t").unwrap().access, t.access);
    assert_eq!(e.mcp.auth_state("t"), Some(McpAuthState::SignedIn));
    e.app.shutdown().await.unwrap();
}

// ---- force_mcp (for Task 11) ----

/// A forced renewal runs only for the access token the server refused, ignoring the margin.
#[tokio::test(flavor = "multi_thread")]
async fn force_renews_only_the_stale_token() {
    let e = env(&[]).await;
    let hash = |t: &str| -> [u8; 32] { Sha256::digest(t.as_bytes()).into() };
    let force = |h: [u8; 32]| {
        let app = e.app.clone();
        async move {
            app.with_agent(async |a| a.debug_force_mcp("s", h).await)
                .await
                .unwrap()
        }
    };
    assert_eq!(
        force(hash("another-token")).await,
        Ok(ForceOutcome::AlreadyNewer)
    );
    assert_eq!(refreshes(&e), 0);
    // An hour left: forced all the same.
    assert_eq!(force(hash("mcp-access-1")).await, Ok(ForceOutcome::Renewed));
    assert_eq!(refreshes(&e), 1);
    assert_eq!(stored(&e, "s").unwrap().access.as_str(), "mcp-access-2");
    // The same stale token again: another request renewed it already.
    assert_eq!(
        force(hash("mcp-access-1")).await,
        Ok(ForceOutcome::AlreadyNewer)
    );
    assert_eq!(refreshes(&e), 1);
    // Task 11: the token a forced renewal stored is refused too: not renewed again.
    assert_eq!(
        force(hash("mcp-access-2")).await,
        Ok(ForceOutcome::Repeated)
    );
    assert_eq!(refreshes(&e), 1);
    e.app.shutdown().await.unwrap();

    // Refused for good.
    let e = env(&[]).await;
    let force = |h: [u8; 32]| {
        let app = e.app.clone();
        async move {
            app.with_agent(async |a| a.debug_force_mcp("s", h).await)
                .await
                .unwrap()
        }
    };
    e.mock.arm_mcp_oauth(McpOAuthArm::InvalidGrant);
    assert_eq!(force(hash("mcp-access-1")).await, Ok(ForceOutcome::Refused));
    assert_eq!(
        e.mcp.auth_state("s"),
        Some(McpAuthState::NeedsSignIn(McpNeed::SignInAgain))
    );
    assert_eq!(force(hash("")).await, Ok(ForceOutcome::NoRefresh));
    e.app.shutdown().await.unwrap();

    // No refresh token: nothing to send.
    let e = env(&[McpOAuthArm::NoRefreshToken]).await;
    let out = e
        .app
        .with_agent(async |a| a.debug_force_mcp("s", hash("mcp-access-1")).await)
        .await
        .unwrap();
    assert_eq!(out, Ok(ForceOutcome::NoRefresh));
    assert_eq!(refreshes(&e), 0);
    e.app.shutdown().await.unwrap();
}

// ---- mcp_unauthorized (Task 11) ----

/// Host function `mcp_unauthorized` `{ext: "mcp-http", server}`, as the runtime's
/// `AuthProvider` calls it: its answer, or the error JS sees.
async fn unauthorized(e: &Env, server: &str) -> Result<Value, String> {
    let args = json!({"ext": "mcp-http", "server": server}).to_string();
    e.app
        .with_agent(async |a| {
            a.debug_host_call("mcp_unauthorized", Message::json(args))
                .await
                .map(|m| serde_json::from_str(&m.json).unwrap())
        })
        .await
        .unwrap()
}

fn retry() -> Value {
    json!({"retry": true})
}

fn no_retry() -> Value {
    json!({"retry": false})
}

fn needs_user() -> Value {
    json!({"retry": false, "text": SIGN_IN_TEXT})
}

/// One `tools/call` of `s`'s `echo` under lease `k` in session `sid`: the status and the body.
async fn call_raw(e: &Env, sid: &str, k: &str, text: &str) -> (u64, String) {
    let body = rpc(
        7,
        "tools/call",
        json!({"name": "echo", "arguments": {"text": text}}),
    );
    let (status, _, out) = fetch(e, post_args(URL, "s", Some(sid), Some(k), None), &body)
        .await
        .unwrap();
    (status, out)
}

/// A `tools/call` that the server answers 401 (its tokens revoked): its lease, for the resend.
async fn refused_call(e: &Env, sid: &str) -> String {
    e.mock.arm_mcp_oauth(McpOAuthArm::Revoke);
    let k = lease(e, "s", "hi").await;
    assert_eq!(call_raw(e, sid, &k, "hi").await.0, 401);
    k
}

/// The open `McpSignInNeeded` notices of server `s`, as `need`s.
async fn sign_in_notices(e: &Env) -> Vec<String> {
    e.app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::McpSignInNeeded && n.detail["server"] == "s")
        .map(|n| n.detail["need"].as_str().unwrap().to_owned())
        .collect()
}

/// Design Review focus 4 (preflight F16 b): with no 401 recorded, `mcp_unauthorized` answers
/// `{retry: false}` and sends nothing, however often JS asks; a 401 older than 60 s by the
/// broker's clock and a server that is not configured are answered the same. Nothing changes the server's state.
#[tokio::test(flavor = "multi_thread")]
async fn unauthorized_without_401_never_refreshes() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    for _ in 0..20 {
        assert_eq!(unauthorized(&e, "s").await.unwrap(), no_retry());
    }
    assert_eq!(refreshes(&e), 0);
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    // A 401 61 s ago is too old.
    let t0 = e.clock.now_ms();
    refused_call(&e, &sid).await;
    e.clock.set_ms(t0 + 61_000);
    assert_eq!(unauthorized(&e, "s").await.unwrap(), no_retry());
    assert_eq!(unauthorized(&e, "nobody").await.unwrap(), no_retry());
    assert_eq!(refreshes(&e), 0);
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    assert!(sign_in_notices(&e).await.is_empty());
    // Only the `mcp-http` built-in asks.
    let err = e
        .app
        .with_agent(async |a| {
            a.debug_host_call(
                "mcp_unauthorized",
                Message::json(json!({"ext": "other", "server": "s"}).to_string()),
            )
            .await
        })
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        err.starts_with("CapabilityDenied:") || err.starts_with("BadHandle:"),
        "{err}"
    );
    e.app.shutdown().await.unwrap();
}

/// A 401 on a token another request has renewed since: `{retry: true}`, and nothing is sent
/// (`PMO/flow.js` L336–L339).
#[tokio::test(flavor = "multi_thread")]
async fn stale_token_retries_without_refresh() {
    // Short-lived tokens, so the renewal below falls inside the 401's 60 s window.
    let e = env(&[McpOAuthArm::ExpiresIn(40)]).await;
    let sid = init(&e, URL, "s").await;
    let k = refused_call(&e, &sid).await;
    // Another request renews inside the margin meanwhile.
    expire_in(&e, "s", 10_000);
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 1);
    assert_eq!(unauthorized(&e, "s").await.unwrap(), retry());
    assert_eq!(refreshes(&e), 1);
    // The resent call carries the new token.
    let (status, out) = call_raw(&e, &sid, &k, "hi").await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    e.app.shutdown().await.unwrap();
}

/// The server revoked the access token: one forced renewal, ignoring the margin (an hour is
/// left), and the resent call succeeds. Asking again about the same 401 sends nothing more.
#[tokio::test(flavor = "multi_thread")]
async fn revoked_token_renews_once() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    let k = refused_call(&e, &sid).await;
    assert_eq!(unauthorized(&e, "s").await.unwrap(), retry());
    assert_eq!(refreshes(&e), 1);
    assert_eq!(stored(&e, "s").unwrap().access.as_str(), "mcp-access-2");
    let (status, out) = call_raw(&e, &sid, &k, "hi").await;
    assert_eq!(status, 200, "{out}");
    assert!(out.contains("\"hi\""), "{out}");
    assert_eq!(unauthorized(&e, "s").await.unwrap(), retry());
    assert_eq!(refreshes(&e), 1);
    assert_eq!(e.mcp.auth_state("s"), Some(McpAuthState::SignedIn));
    assert!(sign_in_notices(&e).await.is_empty());
    e.app.shutdown().await.unwrap();
    let (rows, _) = audit(&e);
    assert_eq!(rows, [row("ok", "as.test")]);
}

/// The server refuses the renewed token too: no second renewal. The server needs a sign-in
/// again (`sign-in-again`, one notice, out of `mcp_config`), and the stored tokens are kept:
/// a server that rejects good tokens must not wipe them.
#[tokio::test(flavor = "multi_thread")]
async fn second_401_needs_sign_in_keeps_refresh() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    let k = refused_call(&e, &sid).await;
    assert_eq!(unauthorized(&e, "s").await.unwrap(), retry());
    assert_eq!(call_raw(&e, &sid, &k, "hi").await.0, 200);
    let renewed = stored(&e, "s").unwrap();
    assert_eq!(
        (renewed.access.as_str(), renewed.refresh.as_str()),
        ("mcp-access-2", "mcp-refresh-2")
    );
    refused_call(&e, &sid).await;
    assert_eq!(unauthorized(&e, "s").await.unwrap(), needs_user());
    assert_eq!(refreshes(&e), 1, "no second renewal");
    assert_eq!(stored(&e, "s").unwrap(), renewed);
    assert_eq!(
        e.mcp.auth_state("s"),
        Some(McpAuthState::NeedsSignIn(McpNeed::SignInAgain))
    );
    assert_eq!(
        one(&e.app, "s").await.sign_in_need.as_deref(),
        Some("sign-in-again")
    );
    assert_eq!(sign_in_notices(&e).await, ["sign-in-again"]);
    assert!(mcp_config_names(&e).await.is_empty());
    // Asked again: the same answer, nothing sent, still one notice.
    assert_eq!(unauthorized(&e, "s").await.unwrap(), needs_user());
    assert_eq!(refreshes(&e), 1);
    assert_eq!(sign_in_notices(&e).await.len(), 1);
    e.app.shutdown().await.unwrap();
}

/// Phase 4 `BodyWatch`: a `tools/list` answered 401, resent by the runtime once the sign-in is
/// renewed, is classified again and its 2xx answer observed as any other. The server is not
/// tainted, and its read-only opt-in, turned on before the revoke, still matches its pins.
#[tokio::test(flavor = "multi_thread")]
async fn retry_after_401_observed_normally() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    let list = |id: u64| {
        let (e, sid) = (&e, sid.clone());
        async move {
            fetch(
                e,
                post_args(URL, "s", Some(&sid), None, None),
                &rpc(id, "tools/list", json!({})),
            )
            .await
            .unwrap()
        }
    };
    let (status, _, out) = list(2).await;
    assert_eq!(status, 200, "{out}");
    let shown = one(&e.app, "s").await.shown;
    within(
        "opt in",
        e.app.set_mcp_read_only_auto("s", true, shown.as_deref()),
    )
    .await
    .unwrap();
    assert_eq!(e.mcp.auto_allowed("s"), ["echo"]);
    e.mock.arm_mcp_oauth(McpOAuthArm::Revoke);
    let (status, _, _) = list(3).await;
    assert_eq!(status, 401);
    assert_eq!(unauthorized(&e, "s").await.unwrap(), retry());
    // The same request again, as the transport resends it.
    let (status, _, out) = list(3).await;
    assert_eq!(status, 200, "{out}");
    assert!(out.contains("\"echo\""), "{out}");
    assert_eq!(e.mcp.auto_allowed("s"), ["echo"], "not tainted, pins match");
    let s = one(&e.app, "s").await;
    assert!(s.read_only_auto, "{s:?}");
    let changed = e
        .app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::McpChanged)
        .count();
    assert_eq!(changed, 0);
    assert_eq!(refreshes(&e), 1);
    e.app.shutdown().await.unwrap();
}

/// A 403 `insufficient_scope` is never renewed (a refresh keeps the granted scope): the server
/// needs more access, and the answer has the text the agent's tool error carries.
#[tokio::test(flavor = "multi_thread")]
async fn insufficient_scope_never_renews() {
    let e = env(&[]).await;
    let sid = init(&e, URL, "s").await;
    e.mock.arm_mcp_oauth(McpOAuthArm::InsufficientScope);
    let k = lease(&e, "s", "hi").await;
    assert_eq!(call_raw(&e, &sid, &k, "hi").await.0, 403);
    // Egress marked it itself, before anything asks (review I1: Rust's nudge may drop the server
    // before the 403 reaches the runtime, which then asks after the close).
    assert_eq!(
        e.mcp.auth_state("s"),
        Some(McpAuthState::NeedsSignIn(McpNeed::MoreAccess))
    );
    // The answer's text is the runtime's tool error, word for word (the end-to-end turn:
    // `mcp_http::agent_sees_more_access_text`); asked again, the same.
    for _ in 0..2 {
        let answer = unauthorized(&e, "s").await.unwrap();
        assert_eq!(answer, needs_user());
        assert_eq!(answer["text"], SIGN_IN_TEXT);
    }
    assert_eq!(refreshes(&e), 0);
    assert_eq!(
        e.mcp.auth_state("s"),
        Some(McpAuthState::NeedsSignIn(McpNeed::MoreAccess))
    );
    assert_eq!(
        one(&e.app, "s").await.sign_in_need.as_deref(),
        Some("more-access")
    );
    assert_eq!(sign_in_notices(&e).await, ["more-access"]);
    assert_eq!(stored(&e, "s").unwrap().access.as_str(), "mcp-access-1");
    e.app.shutdown().await.unwrap();
}

/// A sign-in as a backup carries it has no access token of its own: it is renewed before its
/// first use.
#[tokio::test(flavor = "multi_thread")]
async fn restored_mcp_sign_in_is_renewed() {
    let e = env(&[]).await;
    let exported = store(&e).exportable().unwrap();
    let entries: Vec<Value> = serde_json::from_slice(&exported).unwrap();
    let entry = entries
        .into_iter()
        .find(|v| v["binding"]["name"] == "mcp-s")
        .unwrap();
    store(&e)
        .debug_put_credential(
            serde_json::from_value(entry["binding"].clone()).unwrap(),
            serde_json::from_value(entry["credential"].clone()).unwrap(),
        )
        .unwrap();
    let sid = init(&e, URL, "s").await;
    assert_eq!(call(&e, &sid).await.unwrap(), "hi");
    assert_eq!(refreshes(&e), 1);
    assert_eq!(stored(&e, "s").unwrap().access.as_str(), "mcp-access-2");
    e.app.shutdown().await.unwrap();
}
