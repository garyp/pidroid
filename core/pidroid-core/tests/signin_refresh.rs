//! Plan 2h Task 7: refreshing a ChatGPT sign-in's tokens inside egress (spec C5, "Refresh inside
//! egress"; 2g C20 item 4; pre-flight F1, F3, F9, F14; Review Focus 3).
//!
//! Each test runs a real app on the mock: a ChatGPT sign-in through the mock's authorize page
//! stores the mock's tokens (`put_credential` through the running agent), and a [`ManualClock`]
//! moves the stored expiry inside the 5-minute margin. No test uses a real account (C9).

use crate::common;

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{config_without_key, row_models, test_cipher, within};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus, DebugSignIn};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{Clock, GrantScope, ManualClock};
use pidroid_core::datadir::DataDir;
use pidroid_core::egress::{check_and_substitute, PreparedHeader, PreparedRequest};
use pidroid_core::models::AgentChoice;
use pidroid_core::policy::{PolicyStore, RecordingSink};
use pidroid_core::providers::auth_origins;
use pidroid_core::providers::custom::{CustomModel, CustomProvider};
use pidroid_core::runtime::Message;
use pidroid_core::secrets::{Credential, OAuthCredential, SecretStore, SECRETS_FILE};
use pidroid_core::signin::session::SignInState;
use serde_json::{json, Value};
use test_support::mock_provider::{MockProvider, OAuthArm, MOCK_TEST_CLIENT_ID};
use zeroize::Zeroizing;

const SECRET: &str = "provider-openai";
const PLACEHOLDER: &str = "Bearer pidroid-secret:provider-openai";
const EXPIRED: &str = "sign_in_expired: OpenAI needs you to sign in again in Settings → Providers.";
const FAILED_503: &str =
    "sign_in_refresh_failed: Could not renew the OpenAI sign-in: HTTP 503. Try again.";
/// Inside the 5-minute margin.
const FOUR_MIN_MS: i64 = 240_000;

struct Env {
    mock: MockProvider,
    dir: tempfile::TempDir,
    app: Arc<App>,
    clock: Arc<ManualClock>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// An app on a fresh mock with no key and a manual clock, then signed in to OpenAI with ChatGPT
/// (the mock's `mock-access-1` and `mock-refresh-1`).
async fn env() -> Env {
    let mock = MockProvider::start(0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut agent = config_without_key(dir.path(), &mock.origin());
    for o in auth_origins()
        .into_iter()
        .chain(["https://example.com".to_string()])
    {
        if !agent.origin_rewrites.iter().any(|(from, _)| *from == o) {
            agent.origin_rewrites.push((o, mock.origin()));
        }
    }
    let clock = Arc::new(ManualClock::new(now_ms()));
    agent.clock = clock.clone();
    let mut cfg = AppConfig::new(agent, pidroid_core::waker::RecordingPlatform::new());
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
    let e = Env {
        mock,
        dir,
        app,
        clock,
    };
    sign_in(&e).await;
    assert_eq!(e.app.status(), AppStatus::Running);
    e
}

fn plain() -> reqwest::Client {
    #[allow(deprecated)] // ring has no post-quantum key exchange; see rustls 0.23.48
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// A ChatGPT sign-in through the mock's authorize page (the browser's two GETs).
async fn sign_in(e: &Env) {
    let s = within("start_sign_in", e.app.start_sign_in("openai", "chatgpt"))
        .await
        .unwrap();
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let html = plain()
        .get(&s.url)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let end = html.find("\">Allow</a>").unwrap();
    let start = html[..end].rfind("href=\"").unwrap() + 6;
    let allow = html[start..end].replace("&amp;", "&");
    let status = plain().get(&allow).send().await.unwrap().status();
    assert_eq!(status, 200);
    let end = within("sign-in", rx.wait_for(|s| s.is_terminal()))
        .await
        .unwrap()
        .clone();
    assert_eq!(
        end,
        SignInState::Done {
            provider: "OpenAI".into()
        }
    );
}

/// A store over the same data directory (the store takes no lock).
fn store(e: &Env) -> SecretStore {
    SecretStore::open(
        e.dir.path().join("keys").join(SECRETS_FILE),
        test_cipher(e.dir.path()),
        Arc::new(RecordingSink::default()),
    )
}

/// The stored OpenAI credential, `None` when absent.
fn stored(e: &Env) -> Option<OAuthCredential> {
    match store(e).credential_for_test(SECRET).unwrap() {
        Some((_, Credential::Oauth(c))) => Some(c),
        Some((_, other)) => panic!("not an oauth credential: {other:?}"),
        None => None,
    }
}

/// Moves the clock so the stored access token has `left_ms` before it expires.
fn expire_in(e: &Env, left_ms: i64) {
    let c = stored(e).expect("a stored sign-in");
    e.clock
        .set_ms(u64::try_from(c.expires_ms - left_ms).unwrap());
}

fn openai_model() -> AgentChoice {
    AgentChoice {
        provider: "openai".into(),
        model_id: row_models("openai").remove(0).id,
        thinking_level: "off".into(),
    }
}

async fn status_text(e: &Env) -> String {
    e.app
        .providers()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == "openai")
        .unwrap()
        .status_text
}

/// A new conversation on OpenAI and one turn in it: the turn's error text, or the assistant's
/// last answer.
async fn turn(e: &Env) -> Result<String, String> {
    let conv = within("new", e.app.new_conversation(Some(openai_model())))
        .await
        .map_err(|err| err.to_string())?;
    turn_in(e, &conv).await
}

async fn turn_in(e: &Env, conv: &str) -> Result<String, String> {
    within("submit", e.app.submit_text("say it", vec![]))
        .await
        .map_err(|err| err.to_string())?;
    let transcript = e
        .app
        .with_agent(async |a| a.transcript_of(Some(conv)).await)
        .await
        .unwrap()
        .unwrap();
    Ok(transcript
        .iter()
        .rev()
        .find(|(role, _)| role == "assistant")
        .map(|(_, t)| t.clone())
        .unwrap_or_default())
}

/// `fetch_open` through the running agent's egress: its status, or the refusal's text.
async fn fetch(e: &Env, args: Value, bufs: Vec<Vec<u8>>) -> Result<u64, String> {
    e.app
        .with_agent(async |a| {
            let out = a
                .debug_host_call(
                    "fetch_open",
                    Message {
                        json: args.to_string(),
                        bufs,
                    },
                )
                .await?;
            let v: Value = serde_json::from_str(&out.json).unwrap();
            Ok(v["status"].as_u64().unwrap())
        })
        .await
        .unwrap()
}

/// Waits until the mock has seen `n` refresh grants.
async fn until_refreshes(e: &Env, n: u64) {
    let t0 = Instant::now();
    while e.mock.oauth_refreshes() < n {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "no refresh reached the mock"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// ---- the tests ----

/// A token with more than 5 minutes left is used as it is.
#[tokio::test(flavor = "multi_thread")]
async fn fresh_token_no_refresh() {
    let e = env().await;
    let answer = turn(&e).await.unwrap();
    assert!(answer.contains("(auth ok)"), "{answer}");
    assert_eq!(e.mock.oauth_refreshes(), 0);
    assert_eq!(e.mock.oauth_bearers().last().unwrap(), "mock-access-1");
    e.app.shutdown().await.unwrap();
}

/// 4 minutes left: one refresh first, then the request carries the new access token.
#[tokio::test(flavor = "multi_thread")]
async fn under_margin_refreshes_first() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    let answer = turn(&e).await.unwrap();
    assert!(answer.contains("(auth ok)"), "{answer}");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    assert_eq!(e.mock.oauth_bearers(), ["mock-access-2"]);
    let c = stored(&e).unwrap();
    assert_eq!(c.access.as_str(), "mock-access-2");
    assert_eq!(c.refresh.as_str(), "mock-refresh-2");
    let now = i64::try_from(e.clock.now_ms()).unwrap();
    assert_eq!(c.expires_ms, now + 3_600_000);
    assert_eq!(c.meta.unwrap()["clientId"], "pidroid-test-issued");
    assert_eq!(status_text(&e).await, "Signed in");
    e.app.shutdown().await.unwrap();
    // The refresh is audited, without a token.
    let dd = Arc::new(DataDir::open(e.dir.path().to_path_buf()).unwrap());
    let rows = PolicyStore::in_data_dir(dd)
        .unwrap()
        .audit_tail(10_000)
        .unwrap();
    let refreshes: Vec<String> = rows
        .iter()
        .filter(|r| r.kind == "SignInRefresh")
        .map(|r| r.detail.to_string())
        .collect();
    assert_eq!(
        refreshes,
        [json!({"provider": "openai", "outcome": "ok"}).to_string()]
    );
    for r in &rows {
        let text = format!("{} {}", r.kind, r.detail);
        for tok in e.mock.issued_tokens() {
            assert!(!text.contains(&tok), "{tok} in {text}");
        }
    }
}

/// Two turns at once under the margin make one refresh between them.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_requests_one_refresh() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(300)));
    let model = openai_model();
    let (a, b) = e
        .app
        .with_agent(async |agent| {
            let c1 = agent.create_conversation(Some(&model)).await.unwrap();
            let c2 = agent.create_conversation(Some(&model)).await.unwrap();
            let (r1, r2) = tokio::join!(
                agent.submit("say it", "r1", Some(&c1)),
                agent.submit("say it", "r2", Some(&c2))
            );
            r1.unwrap();
            r2.unwrap();
            (
                agent.transcript_of(Some(&c1)).await.unwrap(),
                agent.transcript_of(Some(&c2)).await.unwrap(),
            )
        })
        .await
        .unwrap();
    for t in [a, b] {
        assert!(
            t.iter()
                .any(|(r, x)| r == "assistant" && x.contains("(auth ok)")),
            "{t:?}"
        );
    }
    assert_eq!(e.mock.oauth_refreshes(), 1);
    assert_eq!(e.mock.oauth_bearers(), ["mock-access-2", "mock-access-2"]);
    e.app.shutdown().await.unwrap();
}

/// A request aborted while its refresh is in flight: the refresh still finishes and is stored.
#[tokio::test(flavor = "multi_thread")]
async fn dropped_request_still_stores() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(300)));
    let args = json!({
        "method": "GET",
        "url": "https://api.openai.com/v1/models",
        "headers": [["authorization", PLACEHOLDER]],
        "body": null,
        "requestId": "drop-me",
    });
    let app = e.app.clone();
    let open = tokio::spawn(async move {
        app.with_agent(async |a| {
            a.debug_host_call("fetch_open", Message::json(args.to_string()))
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
    assert_eq!(stored(&e).unwrap().refresh.as_str(), "mock-refresh-1");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let c = stored(&e).unwrap();
    assert_eq!(c.access.as_str(), "mock-access-2");
    assert_eq!(c.refresh.as_str(), "mock-refresh-2");
    e.app.shutdown().await.unwrap();
}

/// `invalid_grant` expires the sign-in: the request is refused, the status is `Sign in again`,
/// the stored entry is the expired shape, and a new conversation on OpenAI needs a new pick.
#[tokio::test(flavor = "multi_thread")]
async fn invalid_grant_expires() {
    let e = env().await;
    let meta = stored(&e).unwrap().meta;
    expire_in(&e, FOUR_MIN_MS);
    e.mock.arm_oauth(OAuthArm::InvalidGrant);
    let err = turn(&e).await.unwrap_err();
    assert!(err.contains(EXPIRED), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    assert_eq!(status_text(&e).await, "Sign in again");
    assert_eq!(
        stored(&e).unwrap(),
        OAuthCredential::expired_shape("chatgpt", meta)
    );
    // Egress holds no value for it.
    let values = store(&e).bindings_with_values_for_test().unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].1, "");
    // A later request is refused the same way, without a refresh.
    let err = fetch(
        &e,
        json!({"method": "GET", "url": "https://api.openai.com/v1/models",
               "headers": [["authorization", PLACEHOLDER]], "body": null}),
        vec![],
    )
    .await
    .unwrap_err();
    assert_eq!(err, EXPIRED);
    assert_eq!(e.mock.oauth_refreshes(), 1);
    let err = e
        .app
        .new_conversation(Some(openai_model()))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::ModelUnavailable { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        "This conversation's provider needs you to sign in again."
    );
    e.app.shutdown().await.unwrap();
}

/// A 5xx refuses only that request, and refreshes back off for 30 s; the status stays.
#[tokio::test(flavor = "multi_thread")]
async fn server_error_one_request_backoff() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock.arm_oauth(OAuthArm::ServerError);
    let conv = within("new", e.app.new_conversation(Some(openai_model())))
        .await
        .unwrap();
    let err = turn_in(&e, &conv).await.unwrap_err();
    assert!(err.contains(FAILED_503), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    assert_eq!(status_text(&e).await, "Signed in");
    assert_eq!(stored(&e).unwrap().refresh.as_str(), "mock-refresh-1");
    // Within 30 s: refused again with the same reason, and no refresh is sent.
    e.clock.advance_ms(29_000);
    let err = turn_in(&e, &conv).await.unwrap_err();
    assert!(err.contains(FAILED_503), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    // After 30 s one is.
    e.clock.advance_ms(1_000);
    let answer = turn_in(&e, &conv).await.unwrap();
    assert!(answer.contains("(auth ok)"), "{answer}");
    assert_eq!(e.mock.oauth_refreshes(), 2);
    e.app.shutdown().await.unwrap();
}

/// Review Focus 3: a sign-out while a refresh is in flight is not undone by it.
#[tokio::test(flavor = "multi_thread")]
async fn signout_during_refresh_not_restored() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(300)));
    let conv = within("new", e.app.new_conversation(Some(openai_model())))
        .await
        .unwrap();
    let app = e.app.clone();
    let submit = tokio::spawn(async move { app.submit_text("say it", vec![]).await });
    until_refreshes(&e, 1).await;
    e.app.remove_provider_credential("openai").await.unwrap();
    assert!(stored(&e).is_none());
    let _ = within("submit", submit).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(stored(&e).is_none());
    assert!(!e
        .mock
        .oauth_bearers()
        .contains(&"mock-access-2".to_string()));
    let _ = conv;
    e.app.shutdown().await.unwrap();
}

/// Review Focus 3: a new sign-in while a refresh is in flight stands.
#[tokio::test(flavor = "multi_thread")]
async fn signin_during_refresh_keeps_new() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(1500)));
    within("new", e.app.new_conversation(Some(openai_model())))
        .await
        .unwrap();
    let app = e.app.clone();
    let submit = tokio::spawn(async move { app.submit_text("say it", vec![]).await });
    until_refreshes(&e, 1).await;
    sign_in(&e).await;
    let new = stored(&e).unwrap();
    assert_eq!(new.refresh.as_str(), "mock-refresh-2");
    within("submit", submit).await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The refresh's own rotation (`mock-refresh-3`) was not stored over the new sign-in.
    assert_eq!(stored(&e).unwrap(), new);
    assert_eq!(e.mock.oauth_bearers().last().unwrap(), "mock-access-2");
    e.app.shutdown().await.unwrap();
}

/// F3: a refresh that has been sent completes on the core runtime even when the agent closes.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_survives_agent_close() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(500)));
    within("new", e.app.new_conversation(Some(openai_model())))
        .await
        .unwrap();
    let app = e.app.clone();
    let submit = tokio::spawn(async move { app.submit_text("say it", vec![]).await });
    until_refreshes(&e, 1).await;
    within("shutdown", e.app.shutdown()).await.unwrap();
    let _ = submit.await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let c = stored(&e).unwrap();
    assert_eq!(c.refresh.as_str(), "mock-refresh-2");
    assert_eq!(c.access.as_str(), "mock-access-2");
    // The mock rotated the old refresh token away.
    let body =
        "grant_type=refresh_token&client_id=pidroid-test-issued&refresh_token=mock-refresh-1";
    let r = plain()
        .post(format!("{}/api/accounts/oauth/token", e.mock.origin()))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 400);
    assert!(r.text().await.unwrap().contains("invalid_grant"));
}

/// F9: a refresh answer without `refresh_token` keeps the old one.
#[tokio::test(flavor = "multi_thread")]
async fn no_refresh_token_keeps_old() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock.arm_oauth(OAuthArm::NoRefreshToken);
    let answer = turn(&e).await.unwrap();
    assert!(answer.contains("(auth ok)"), "{answer}");
    let c = stored(&e).unwrap();
    assert_eq!(c.access.as_str(), "mock-access-2");
    assert_eq!(c.refresh.as_str(), "mock-refresh-1");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    e.app.shutdown().await.unwrap();
}

/// The oauth placeholder goes only in its slot toward its origin: in the body, in `x-api-key`,
/// toward another granted origin or toward the auth server it is refused, and no refresh is
/// made for a refused request.
#[tokio::test(flavor = "multi_thread")]
async fn oauth_placeholder_only_in_slot() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.app
        .with_agent(async |a| {
            common::set_origin(
                &a.grants(),
                "https://example.com",
                Mode::Allow,
                GrantScope::Always,
            )
            .unwrap()
        })
        .await
        .unwrap();
    let api = "https://api.openai.com/v1/models";
    let cases = [
        (
            json!({"method": "POST", "url": api, "headers": [], "body": {"$buf": 0}}),
            vec![b"{\"k\":\"pidroid-secret:provider-openai\"}".to_vec()],
        ),
        (
            json!({"method": "GET", "url": api,
                   "headers": [["x-api-key", "pidroid-secret:provider-openai"]], "body": null}),
            vec![],
        ),
        (
            json!({"method": "GET", "url": "https://example.com/page/article.html",
                   "headers": [["authorization", PLACEHOLDER]], "body": null}),
            vec![],
        ),
        (
            json!({"method": "GET", "url": "https://auth.openai.com/api/accounts/authorize",
                   "headers": [["authorization", PLACEHOLDER]], "body": null}),
            vec![],
        ),
    ];
    let served = e.mock.served();
    for (args, bufs) in cases {
        let err = fetch(&e, args.clone(), bufs).await.unwrap_err();
        assert!(err.starts_with("PlaceholderMisuse:"), "{args}: {err}");
    }
    assert_eq!(e.mock.oauth_refreshes(), 0);
    assert_eq!(e.mock.served(), served);
    // In its slot toward its origin it is sent, after a refresh.
    let status = fetch(
        &e,
        json!({"method": "GET", "url": api, "headers": [["authorization", PLACEHOLDER]],
               "body": null}),
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(status, 200);
    assert_eq!(e.mock.oauth_refreshes(), 1);
    e.app.shutdown().await.unwrap();
}

/// C15: a 401 from the model API changes nothing: no refresh, no expiry, the status stays.
#[tokio::test(flavor = "multi_thread")]
async fn model_401_does_not_expire() {
    let e = env().await;
    let before = stored(&e).unwrap();
    e.mock.arm_model_401();
    let err = turn(&e).await.unwrap_err();
    assert!(
        err.contains("401") || err.contains("Incorrect API key"),
        "{err}"
    );
    assert_eq!(e.mock.oauth_refreshes(), 0);
    assert_eq!(status_text(&e).await, "Signed in");
    assert_eq!(stored(&e).unwrap(), before);
    e.app.shutdown().await.unwrap();
}

/// Task 2 deferred finding: an `oauth` entry with no refresh token gives egress no value, even
/// when it still holds an access token, and an empty value is never substituted.
#[test]
fn expired_entry_has_no_egress_value() {
    let dir = tempfile::tempdir().unwrap();
    let dd = DataDir::open(dir.path().to_path_buf()).unwrap();
    let s = SecretStore::open(
        dd.secrets_file(),
        test_cipher(dir.path()),
        Arc::new(RecordingSink::default()),
    );
    let b = pidroid_core::providers::method_binding(
        pidroid_core::providers::builtin("openai").unwrap(),
        "chatgpt",
    )
    .unwrap();
    let c = OAuthCredential {
        method: "chatgpt".into(),
        access: "still-an-access-token".to_string().into(),
        refresh: String::new().into(),
        expires_ms: 1,
        account: None,
        scopes: None,
        meta: None,
    };
    s.debug_put_credential(b, Credential::Oauth(c)).unwrap();
    let values = s.bindings_with_values_for_test().unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].1, "");
    let mut req = PreparedRequest {
        method: "GET".into(),
        url: url::Url::parse("https://api.openai.com/v1/models").unwrap(),
        headers: vec![PreparedHeader::new("authorization", PLACEHOLDER)],
        body: None,
        provider_tag: None,
    };
    let err = check_and_substitute(&mut req, &values)
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        "PlaceholderMisuse: pidroid-secret:provider-openai has no value"
    );
    assert_eq!(req.headers[0].value, PLACEHOLDER);
}

/// Fix round 1: the close waits for a refresh in flight, which still stores, so the data
/// directory is free when it returns and an immediate reopen succeeds.
#[tokio::test(flavor = "multi_thread")]
async fn close_during_refresh_then_reopen() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    // Longer than the data directory's lock wait (1 s).
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(3000)));
    // A request of its own (no turn), aborted once its refresh is sent, so nothing holds the
    // agent and it closes at once while the refresh stalls.
    let args = json!({"method": "GET", "url": "https://api.openai.com/v1/models",
                      "headers": [["authorization", PLACEHOLDER]], "body": null,
                      "requestId": "close-me"});
    let app = e.app.clone();
    let open = tokio::spawn(async move {
        app.with_agent(async |a| {
            a.debug_host_call("fetch_open", Message::json(args.to_string()))
                .await
                .map(|_| ())
        })
        .await
    });
    until_refreshes(&e, 1).await;
    e.app
        .with_agent(async |a| {
            a.debug_host_call(
                "fetch_abort",
                Message::json(json!({"requestId": "close-me"}).to_string()),
            )
            .await
        })
        .await
        .unwrap()
        .unwrap();
    let err = within("open", open).await.unwrap().unwrap().unwrap_err();
    assert!(err.starts_with("Aborted:"), "{err}");
    within("shutdown", e.app.shutdown()).await.unwrap();
    // The close returned once the refresh had stored.
    let c = stored(&e).unwrap();
    assert_eq!(c.refresh.as_str(), "mock-refresh-2");
    assert_eq!(c.access.as_str(), "mock-access-2");
    assert_eq!(
        within("reopen", e.app.app_opened()).await,
        AppStatus::Running
    );
    let answer = turn(&e).await.unwrap();
    assert!(answer.contains("(auth ok)"), "{answer}");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    e.app.shutdown().await.unwrap();
}

/// Fix round 1: a placeholder in its slot and also elsewhere is refused `PlaceholderMisuse` and
/// audited, and starts no refresh, whether the sign-in is about to expire or expired.
#[tokio::test(flavor = "multi_thread")]
async fn misuse_beside_slot_refused_before_refresh() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    let api = "https://api.openai.com/v1/models";
    let in_body = || {
        (
            json!({"method": "POST", "url": api,
                   "headers": [["authorization", PLACEHOLDER]], "body": {"$buf": 0}}),
            vec![b"{\"k\":\"pidroid-secret:provider-openai\"}".to_vec()],
        )
    };
    let twice = json!({"method": "GET", "url": api,
        "headers": [["authorization", PLACEHOLDER],
                    ["x-api-key", "pidroid-secret:provider-openai"]], "body": null});
    let served = e.mock.served();
    let (args, bufs) = in_body();
    let err = fetch(&e, args, bufs).await.unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    let err = fetch(&e, twice.clone(), vec![]).await.unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 0);
    assert_eq!(e.mock.served(), served);
    // Expired: in its slot alone it is `sign_in_expired`; beside a misuse, still misuse.
    e.mock.arm_oauth(OAuthArm::InvalidGrant);
    let err = fetch(
        &e,
        json!({"method": "GET", "url": api, "headers": [["authorization", PLACEHOLDER]],
               "body": null}),
        vec![],
    )
    .await
    .unwrap_err();
    assert_eq!(err, EXPIRED);
    assert_eq!(e.mock.oauth_refreshes(), 1);
    let (args, bufs) = in_body();
    let err = fetch(&e, args, bufs).await.unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    let err = fetch(&e, twice, vec![]).await.unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    e.app.shutdown().await.unwrap();
    let places = refused_places(&e);
    let body = places.iter().filter(|p| *p == "body").count();
    let header = places.iter().filter(|p| p.starts_with("header:")).count();
    assert_eq!((body, header), (2, 2), "{places:?}");
}

/// The `place` of each `PlaceholderRefused` audit row in `e`'s data dir, once its app is shut
/// down.
fn refused_places(e: &Env) -> Vec<String> {
    let dd = Arc::new(DataDir::open(e.dir.path().to_path_buf()).unwrap());
    PolicyStore::in_data_dir(dd)
        .unwrap()
        .audit_tail(10_000)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == "PlaceholderRefused")
        .map(|r| r.detail["place"].as_str().unwrap().to_string())
        .collect()
}

/// Phase 2i: a keyed custom provider `custom-x` saved on the mock's origin (its key `test-key`).
async fn save_keyed_custom(e: &Env) {
    let p = CustomProvider {
        name: "x".into(),
        base_url: format!("{}/v1", e.mock.origin()),
        local_network: true,
        key: true,
        models: vec![CustomModel {
            id: "m".into(),
            name: None,
            context_window: None,
            input: None,
        }],
    };
    within(
        "save",
        e.app
            .save_custom_provider(p, None, Some(Zeroizing::new("test-key".into()))),
    )
    .await
    .unwrap();
}

/// Phase 2i (Q3, pre-flight F1): the OpenAI sign-in's placeholder beside another provider's key is
/// refused before the token is read, so a sign-in under the refresh margin is not renewed.
#[tokio::test(flavor = "multi_thread")]
async fn two_keys_refused_before_refresh() {
    let e = env().await;
    save_keyed_custom(&e).await;
    expire_in(&e, 60_000);
    let served = e.mock.served();
    let err = fetch(
        &e,
        json!({"method": "GET", "url": "https://api.openai.com/v1/models",
               "headers": [["authorization", PLACEHOLDER],
                           ["authorization", "Bearer pidroid-secret:provider-custom-x"]],
               "body": null}),
        vec![],
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    assert!(err.contains("carries the keys of two providers"), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 0);
    assert_eq!(e.mock.served(), served);
    e.app.shutdown().await.unwrap();
    assert_eq!(refused_places(&e), ["header:authorization"]);
}

/// Phase 2i: the OpenAI sign-in's placeholder with another provider's tag is refused before the
/// token is read, so a sign-in under the refresh margin is not renewed.
#[tokio::test(flavor = "multi_thread")]
async fn conflicting_tag_refused_before_refresh() {
    let e = env().await;
    save_keyed_custom(&e).await;
    expire_in(&e, 60_000);
    let served = e.mock.served();
    let err = fetch(
        &e,
        json!({"method": "GET", "url": "https://api.openai.com/v1/models",
               "headers": [["authorization", PLACEHOLDER], ["x-pidroid-provider", "custom-x"]],
               "body": null}),
        vec![],
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("CapabilityDenied:"), "{err}");
    assert!(err.contains("does not match the key of"), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 0);
    assert_eq!(e.mock.served(), served);
    e.app.shutdown().await.unwrap();
    assert_eq!(refused_places(&e), ["header:x-pidroid-provider"]);
}

/// A sign-in as a backup carries it has no access token of its own: it is renewed before its
/// first use, and never reads as expired.
#[tokio::test(flavor = "multi_thread")]
async fn restored_sign_in_is_renewed() {
    let e = env().await;
    let exported = store(&e).exportable().unwrap();
    let text = std::str::from_utf8(&exported).unwrap();
    assert!(!text.contains("mock-access-1"), "{text}");
    let entries: Vec<Value> = serde_json::from_str(text).unwrap();
    let entry = entries
        .into_iter()
        .find(|v| v["binding"]["name"] == SECRET)
        .unwrap();
    store(&e)
        .debug_put_credential(
            serde_json::from_value(entry["binding"].clone()).unwrap(),
            serde_json::from_value(entry["credential"].clone()).unwrap(),
        )
        .unwrap();
    assert_eq!(status_text(&e).await, "Signed in");
    let answer = turn(&e).await.unwrap();
    assert!(answer.contains("(auth ok)"), "{answer}");
    assert_eq!(e.mock.oauth_refreshes(), 1);
    assert_eq!(e.mock.oauth_bearers(), ["mock-access-2"]);
    e.app.shutdown().await.unwrap();
}
