//! Plan 2h Task 5: `AuthHttp`, the ChatGPT and OpenRouter token exchanges and the refresh
//! request (spec C15), against the mock OAuth server and canned answers on loopback.

use std::time::Duration;

use pidroid_core::egress::auth_http::{AuthBody, AuthHttp, AuthHttpError};
use pidroid_core::providers::oauth::{CHATGPT, OPENROUTER_OAUTH};
use pidroid_core::signin::exchange::{
    exchange_key, exchange_tokens, refresh_tokens, ExchangeError, TokenAnswer,
};
use pidroid_core::signin::pkce::pkce;
use test_support::mock_provider::{MockProvider, OAuthArm, MOCK_ISSUED_CLIENT_ID};
use test_support::{ScriptedServer, Step};

const OPENAI: &str = "https://auth.openai.com";
const OPENROUTER: &str = "https://openrouter.ai";
const TOKEN_PATH: &str = "/api/accounts/oauth/token";
const REDIRECT: &str = "http://127.0.0.1:1455/auth/callback";

fn http_to(openai: &str, openrouter: &str) -> AuthHttp {
    AuthHttp::new(
        vec![
            (OPENAI.into(), openai.into()),
            (OPENROUTER.into(), openrouter.into()),
        ],
        vec![],
    )
}

fn http(mock: &MockProvider) -> AuthHttp {
    http_to(&mock.origin(), &mock.origin())
}

fn plain() -> reqwest::Client {
    #[allow(deprecated)] // ring has no post-quantum key exchange; see rustls 0.23.48
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// Walks the mock's ChatGPT authorize page and returns the code its `Allow` link carries.
async fn chatgpt_code(mock: &MockProvider, challenge: &str) -> String {
    let url = format!(
        "{}/api/accounts/authorize?client_id={}&response_type=code&code_challenge_method=S256\
         &code_challenge={challenge}&state=s&redirect_uri={REDIRECT}",
        mock.origin(),
        test_support::mock_provider::MOCK_TEST_CLIENT_ID
    );
    let html = plain().get(url).send().await.unwrap().text().await.unwrap();
    let rest = &html[html.find("code=").expect("a code") + 5..];
    rest[..rest.find('&').unwrap()].to_string()
}

async fn openrouter_code(mock: &MockProvider, challenge: &str) -> String {
    let url = format!(
        "{}/auth?callback_url=http://127.0.0.1:1/cb&code_challenge={challenge}\
         &code_challenge_method=S256",
        mock.origin()
    );
    let html = plain().get(url).send().await.unwrap().text().await.unwrap();
    let rest = &html[html.find("cb?code=").expect("a code") + 8..];
    rest[..rest.find('"').unwrap()].to_string()
}

/// A fresh ChatGPT sign-in's exchange against `mock`.
async fn signed_in(mock: &MockProvider, http: &AuthHttp) -> Result<TokenAnswer, ExchangeError> {
    let p = pkce();
    let code = chatgpt_code(mock, &p.challenge).await;
    exchange_tokens(
        http,
        &CHATGPT,
        &code,
        &p.verifier,
        MOCK_ISSUED_CLIENT_ID,
        REDIRECT,
    )
    .await
}

fn json_step(status: u16, body: &str) -> Vec<Step> {
    vec![
        Step::Status(status),
        Step::Header("content-type", "application/json".into()),
        Step::Chunk(body.as_bytes().to_vec()),
        Step::End,
    ]
}

async fn canned(script: Vec<Step>) -> (ScriptedServer, AuthHttp) {
    let server = ScriptedServer::start(vec![(TOKEN_PATH, vec![script])]).await;
    let h = http_to(&server.origin(), &server.origin());
    (server, h)
}

async fn canned_err(status: u16, body: &str) -> ExchangeError {
    let (_s, h) = canned(json_step(status, body)).await;
    refresh_tokens(&h, &CHATGPT, "cid", "r").await.unwrap_err()
}

#[tokio::test]
async fn key_exchange_ok() {
    let mock = MockProvider::start(0).unwrap();
    let p = pkce();
    let code = openrouter_code(&mock, &p.challenge).await;
    let k = exchange_key(&http(&mock), &OPENROUTER_OAUTH, &code, &p.verifier)
        .await
        .unwrap();
    assert!(k.key.starts_with("mock-or-key-"));
    assert!(!format!("{k:?}").contains("mock-or-key"));
}

#[tokio::test]
async fn key_exchange_without_key_refused() {
    let server =
        ScriptedServer::start(vec![("/api/v1/auth/keys", vec![json_step(200, "{}")])]).await;
    let h = http_to(&server.origin(), &server.origin());
    let e = exchange_key(&h, &OPENROUTER_OAUTH, "c", "v")
        .await
        .unwrap_err();
    assert_eq!(e, ExchangeError::NotUnderstood);
    assert_eq!(e.reason("OpenRouter"), "the answer was not understood");
}

#[tokio::test]
async fn token_exchange_ok() {
    let mock = MockProvider::start(0).unwrap();
    let t = signed_in(&mock, &http(&mock)).await.unwrap();
    assert!(t.access.starts_with("mock-access-"));
    assert!(t.refresh.as_ref().unwrap().starts_with("mock-refresh-"));
    assert_eq!(t.expires_in, 3600);
    assert!(t.scopes.iter().any(|s| s == "chatgpt.tokens.use.direct"));
    let d = format!("{t:?}");
    assert!(
        !d.contains("mock-access") && !d.contains("mock-refresh"),
        "{d}"
    );
    assert_eq!(mock.oauth_exchanges(), 1);
}

#[tokio::test]
async fn token_exchange_checks() {
    let mock = MockProvider::start(0).unwrap();
    let h = http(&mock);
    mock.arm_oauth(OAuthArm::MissingIdToken);
    assert_eq!(
        signed_in(&mock, &h).await.unwrap_err(),
        ExchangeError::NotUnderstood
    );

    mock.arm_oauth(OAuthArm::MissingScope);
    let e = signed_in(&mock, &h).await.unwrap_err();
    assert_eq!(e, ExchangeError::MissingScope);
    assert_eq!(
        e.reason("ChatGPT"),
        "the plan lacks API access (chatgpt.tokens.use.direct)"
    );

    mock.arm_oauth(OAuthArm::ExpiresIn(0));
    assert_eq!(
        signed_in(&mock, &h).await.unwrap_err(),
        ExchangeError::NotUnderstood
    );
    mock.arm_oauth(OAuthArm::ExpiresIn(3600));

    let p = pkce();
    let code = chatgpt_code(&mock, &p.challenge).await;
    let e = exchange_tokens(&h, &CHATGPT, &code, &p.verifier, "", REDIRECT)
        .await
        .unwrap_err();
    assert!(e.is_invalid_grant());
    assert_eq!(e.reason("ChatGPT"), "ChatGPT answered invalid_grant");
}

#[tokio::test]
async fn server_error_http_status() {
    let mock = MockProvider::start(0).unwrap();
    mock.arm_oauth(OAuthArm::ServerError);
    let e = signed_in(&mock, &http(&mock)).await.unwrap_err();
    assert_eq!(e.reason("ChatGPT"), "HTTP 503");
    assert!(!e.is_invalid_grant());
}

#[tokio::test]
async fn stall_times_out() {
    let mock = MockProvider::start(0).unwrap();
    let h = http(&mock).with_timeout(Duration::from_millis(100));
    mock.arm_oauth(OAuthArm::Stall(Duration::from_millis(300)));
    let e = refresh_tokens(&h, &CHATGPT, MOCK_ISSUED_CLIENT_ID, "x")
        .await
        .unwrap_err();
    assert_eq!(e, ExchangeError::Net(AuthHttpError::Timeout));
    assert_eq!(e.reason("ChatGPT"), "timed out");
    // The same client still answers without the stall.
    let e = refresh_tokens(&h, &CHATGPT, MOCK_ISSUED_CLIENT_ID, "x")
        .await
        .unwrap_err();
    assert!(e.is_invalid_grant(), "{e:?}");
}

#[tokio::test]
async fn refresh_rotates_and_optional_refresh() {
    let mock = MockProvider::start(0).unwrap();
    let h = http(&mock);
    let t = signed_in(&mock, &h).await.unwrap();
    let r1 = t.refresh.clone().unwrap();
    let t2 = refresh_tokens(&h, &CHATGPT, MOCK_ISSUED_CLIENT_ID, &r1)
        .await
        .unwrap();
    let r2 = t2.refresh.clone().unwrap();
    assert_ne!(*r1, *r2);
    assert_ne!(*t.access, *t2.access);
    // The rotated-out token is spent.
    let e = refresh_tokens(&h, &CHATGPT, MOCK_ISSUED_CLIENT_ID, &r1)
        .await
        .unwrap_err();
    assert!(e.is_invalid_grant());
    mock.arm_oauth(OAuthArm::NoRefreshToken);
    let t3 = refresh_tokens(&h, &CHATGPT, MOCK_ISSUED_CLIENT_ID, &r2)
        .await
        .unwrap();
    assert!(t3.refresh.is_none());
    assert_eq!(mock.oauth_refreshes(), 3);
}

#[tokio::test]
async fn refresh_answer_validated() {
    let mock = MockProvider::start(0).unwrap();
    let h = http(&mock);
    let r = signed_in(&mock, &h).await.unwrap().refresh.unwrap();
    mock.arm_oauth(OAuthArm::MissingScope);
    let e = refresh_tokens(&h, &CHATGPT, MOCK_ISSUED_CLIENT_ID, &r)
        .await
        .unwrap_err();
    assert_eq!(e, ExchangeError::MissingScope);
    assert!(!e.is_invalid_grant());

    let ok = r#"{"access_token":"a","scope":"chatgpt.tokens.use.direct","expires_in":0}"#;
    let e = canned_err(200, ok).await;
    assert_eq!(e, ExchangeError::NotUnderstood);
    assert!(!e.is_invalid_grant());
}

#[tokio::test]
async fn invalid_grant_classified() {
    assert!(canned_err(400, r#"{"error":"invalid_grant"}"#)
        .await
        .is_invalid_grant());
    assert!(canned_err(401, r#"{"error":"invalid_grant"}"#)
        .await
        .is_invalid_grant());
    let e = canned_err(400, r#"{"error":"invalid_request"}"#).await;
    assert!(!e.is_invalid_grant());
    assert_eq!(e.reason("ChatGPT"), "ChatGPT answered invalid_request");
    for e in [
        canned_err(401, "").await,
        canned_err(500, r#"{"error":"invalid_grant"}"#).await,
        canned_err(400, "not json").await,
    ] {
        assert!(!e.is_invalid_grant(), "{e:?}");
    }
    assert_eq!(canned_err(500, "").await, ExchangeError::Http(500));
    // A 2xx with malformed JSON.
    assert_eq!(canned_err(200, "{oops").await, ExchangeError::NotUnderstood);
}

#[tokio::test]
async fn error_text_never_has_body() {
    let e = canned_err(
        400,
        r#"{"error":"x MARK","error_description":"MARK-SECRET"}"#,
    )
    .await;
    let text = format!("{} {e:?}", e.reason("ChatGPT"));
    assert!(!text.contains("MARK"), "{text}");
}

#[tokio::test]
async fn auth_http_origin_allowlist() {
    let server = ScriptedServer::start(vec![("/", vec![json_step(200, "{}")])]).await;
    let h = http_to(&server.origin(), &server.origin());
    let e = h
        .post(
            "https://example.com/",
            AuthBody::Json(serde_json::json!({})),
        )
        .await
        .unwrap_err();
    assert_eq!(e, AuthHttpError::OriginNotAllowed);
    assert_eq!(e.to_string(), "the address is not an auth server");
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn auth_http_no_redirect() {
    let hit = ScriptedServer::start(vec![("/elsewhere", vec![json_step(200, "{}")])]).await;
    let loc = format!("{}/elsewhere", hit.origin());
    let (server, h) = canned(vec![Step::Redirect(302, loc)]).await;
    let a = h
        .post(
            &format!("{OPENAI}{TOKEN_PATH}"),
            AuthBody::Form(vec![("a", "b".into())]),
        )
        .await
        .unwrap();
    assert_eq!(a.status, 302);
    assert!(hit.requests().is_empty());
    let e = exchange_tokens(&h, &CHATGPT, "c", "v", "cid", REDIRECT)
        .await
        .unwrap_err();
    assert_eq!(e, ExchangeError::Http(302));
    assert!(hit.requests().is_empty());
    // Only accept and content-type were chosen; no user agent was set.
    let r = &server.requests()[0];
    assert_eq!(r.method, "POST");
    let has = |k: &str| r.headers.iter().any(|(n, _)| n == k);
    assert!(
        has("accept") && has("content-type") && !has("user-agent"),
        "{:?}",
        r.headers
    );
}

#[tokio::test]
async fn auth_http_answer_cap() {
    let big = "x".repeat(65 * 1024);
    let (_s, h) = canned(json_step(200, &big)).await;
    let e = h
        .post(&format!("{OPENAI}{TOKEN_PATH}"), AuthBody::Form(vec![]))
        .await
        .unwrap_err();
    assert_eq!(e, AuthHttpError::TooLarge);
}

#[tokio::test]
async fn request_shapes_are_upstreams() {
    let (server, h) = canned(json_step(400, "{}")).await;
    let _ = refresh_tokens(&h, &CHATGPT, "cid", "ref").await;
    let _ = exchange_tokens(&h, &CHATGPT, "co de", "ver", "cid", REDIRECT).await;
    let reqs = server.requests();
    assert_eq!(
        String::from_utf8_lossy(&reqs[0].body),
        "grant_type=refresh_token&client_id=cid&refresh_token=ref&resource=https%3A%2F%2Fapi.openai.com%2Fv1"
    );
    assert!(String::from_utf8_lossy(&reqs[1].body).starts_with(
        "grant_type=authorization_code&client_id=cid&code=co+de&code_verifier=ver&redirect_uri="
    ));
}
