//! Phase 5 Task 6: client identity (design "Client identity", D1–D3). Which client an MCP sign-in
//! presents: a client id the user entered, PiDroid's CIMD URL (only with `iss`), a stored DCR
//! client of the same issuer and port, or a new DCR registration, against the mock through
//! `https://mcp.test` and `https://as.test`.

use crate::common;

use std::sync::Arc;

use pidroid_core::app::AppConfig;
use pidroid_core::egress::auth_http::{AuthHttp, AuthScope, DiscoveredHttp};
use pidroid_core::mcp::oauth::client::{choose_client, reusable_port, ClientChoice};
use pidroid_core::mcp::oauth::discovery::{discover, Discovered, SignInFail};
use pidroid_core::mcp::oauth::{McpMeta, Registration};
use pidroid_core::waker::RecordingPlatform;
use serde_json::json;
use test_support::mock_provider::{McpOAuthConfig, MockProvider, MCP_PRESET_CLIENT_ID};
use test_support::{ScriptedServer, Step};
use url::Url;

const AS: &str = "https://as.test";
const MCP: &str = "https://mcp.test";
const SERVER: &str = "https://mcp.test/mcp-oauth";
const CIMD: &str = "https://pidroid.example/oauth/client.json";
const PORT: u16 = 43_123;

fn redirect(port: u16) -> String {
    format!("http://127.0.0.1:{port}/callback")
}

fn start(cfg: McpOAuthConfig) -> MockProvider {
    let mock = MockProvider::start(0).unwrap();
    mock.configure_mcp_oauth(cfg);
    mock
}

/// Discovery of [`SERVER`] against `mock`; DCR then shares its client (F30).
async fn discovered(mock: &MockProvider) -> (DiscoveredHttp, Discovered) {
    let http = Arc::new(AuthHttp::new(
        vec![(AS.into(), mock.origin()), (MCP.into(), mock.origin())],
        vec![],
    ));
    let mut h = http.discovered(AuthScope {
        server_origin: MCP.into(),
        local_network: false,
    });
    let d = discover(&mut h, &Url::parse(SERVER).unwrap(), None, None)
        .await
        .unwrap();
    (h, d)
}

fn registrations(mock: &MockProvider) -> u64 {
    mock.mcp_oauth_counts().registrations
}

/// A stored DCR client of `issuer` registered with `redirect_uri`.
fn stored(issuer: &str, redirect_uri: &str, registration: Registration) -> McpMeta {
    McpMeta {
        issuer: issuer.into(),
        token_endpoint: format!("{AS}/oauth/token"),
        client_id: "mcp-client-stored".into(),
        registration,
        redirect_uri: redirect_uri.into(),
        resource: SERVER.into(),
        server_url: SERVER.into(),
        shown_host: "as.test".into(),
    }
}

#[tokio::test]
async fn preset_wins() {
    let mock = start(McpOAuthConfig {
        cimd: true,
        ..McpOAuthConfig::default()
    });
    let (h, d) = discovered(&mock).await;
    let s = stored(AS, &redirect(PORT), Registration::Dcr);
    let c = choose_client(
        &h,
        &d,
        Some(MCP_PRESET_CLIENT_ID),
        Some(CIMD),
        Some(&s),
        PORT,
    )
    .await
    .unwrap();
    assert_eq!(
        c,
        ClientChoice {
            client_id: MCP_PRESET_CLIENT_ID.into(),
            registration: Registration::Preset,
            redirect_uri: redirect(PORT),
        }
    );
    assert_eq!(registrations(&mock), 0);
}

/// Of the 16 combinations of the four CIMD conditions, only all four choose CIMD; every other
/// one registers (DCR is on).
#[tokio::test]
async fn cimd_needs_all_four() {
    let mock = start(McpOAuthConfig::default());
    let (h, base) = discovered(&mock).await;
    for bits in 0u8..16 {
        let [url_set, supported, none_listed, iss] = [0, 1, 2, 3].map(|i| bits & (1 << i) != 0);
        let mut d = base.clone();
        d.metadata.cimd_supported = supported;
        d.metadata.token_auth_methods = Some(if none_listed {
            vec!["client_secret_basic".into(), "none".into()]
        } else {
            vec!["client_secret_basic".into()]
        });
        d.metadata.iss_supported = iss;
        let before = registrations(&mock);
        let c = choose_client(&h, &d, None, url_set.then_some(CIMD), None, PORT)
            .await
            .unwrap();
        let case = format!("url={url_set} supported={supported} none={none_listed} iss={iss}");
        if bits == 0b1111 {
            assert_eq!(c.registration, Registration::Cimd, "{case}");
            assert_eq!(c.client_id, CIMD, "{case}");
            assert_eq!(c.redirect_uri, redirect(PORT), "{case}");
            assert_eq!(registrations(&mock), before, "{case}");
        } else {
            assert_eq!(c.registration, Registration::Dcr, "{case}");
            assert_eq!(registrations(&mock), before + 1, "{case}");
        }
    }
    // No `token_endpoint_auth_methods_supported` at all does not list `none`.
    let mut d = base.clone();
    d.metadata.cimd_supported = true;
    d.metadata.iss_supported = true;
    d.metadata.token_auth_methods = None;
    let c = choose_client(&h, &d, None, Some(CIMD), None, PORT)
        .await
        .unwrap();
    assert_eq!(c.registration, Registration::Dcr);
    // An empty build URL is unset.
    d.metadata.token_auth_methods = Some(vec!["none".into()]);
    let c = choose_client(&h, &d, None, Some(""), None, PORT)
        .await
        .unwrap();
    assert_eq!(c.registration, Registration::Dcr);
}

#[tokio::test]
async fn dcr_body() {
    let mock = start(McpOAuthConfig::default());
    let (h, d) = discovered(&mock).await;
    let c = choose_client(&h, &d, None, None, None, PORT).await.unwrap();
    assert_eq!(
        c,
        ClientChoice {
            client_id: "mcp-client-1".into(),
            registration: Registration::Dcr,
            redirect_uri: redirect(PORT),
        }
    );
    assert_eq!(
        mock.mcp_oauth_counts().last_registration,
        Some(json!({
            "client_name": "PiDroid",
            "redirect_uris": [redirect(PORT)],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
            "application_type": "native",
            "scope": "mcp.read offline_access",
        }))
    );
    // Without a scope, the body has no `scope`.
    let mut d = d;
    d.scope = None;
    choose_client(&h, &d, None, None, None, PORT).await.unwrap();
    let body = mock.mcp_oauth_counts().last_registration.unwrap();
    assert!(body.get("scope").is_none(), "{body}");
}

#[tokio::test]
async fn client_secret_dropped() {
    let mock = start(McpOAuthConfig {
        registration_secret: true,
        ..McpOAuthConfig::default()
    });
    let (h, d) = discovered(&mock).await;
    let c = choose_client(&h, &d, None, None, None, PORT).await.unwrap();
    assert_eq!(c.registration, Registration::Dcr);
    assert_eq!(c.client_id, "mcp-client-1");
    assert_eq!(registrations(&mock), 1);
    // `ClientChoice` has no field for it; nothing of it is kept.
    assert!(!format!("{c:?}").contains("mock-client-secret"));
}

#[tokio::test]
async fn dcr_reuse_same_issuer_port() {
    let mock = start(McpOAuthConfig::default());
    let (h, d) = discovered(&mock).await;
    let s = stored(AS, &redirect(PORT), Registration::Dcr);
    assert_eq!(reusable_port(Some(&s), AS), Some(PORT));
    let c = choose_client(&h, &d, None, None, Some(&s), PORT)
        .await
        .unwrap();
    assert_eq!(
        c,
        ClientChoice {
            client_id: "mcp-client-stored".into(),
            registration: Registration::Dcr,
            redirect_uri: redirect(PORT),
        }
    );
    assert_eq!(registrations(&mock), 0);
}

#[tokio::test]
async fn dcr_new_when_issuer_or_port_differs() {
    let mock = start(McpOAuthConfig::default());
    let (h, d) = discovered(&mock).await;
    let cases = [
        // Another issuer, or this one with a trailing slash (identical strings only).
        stored("https://other.test", &redirect(PORT), Registration::Dcr),
        stored("https://as.test/", &redirect(PORT), Registration::Dcr),
        // Another port.
        stored(AS, &redirect(PORT + 1), Registration::Dcr),
        // Not a DCR client.
        stored(AS, &redirect(PORT), Registration::Preset),
        stored(AS, &redirect(PORT), Registration::Cimd),
    ];
    for (i, s) in cases.iter().enumerate() {
        let c = choose_client(&h, &d, None, None, Some(s), PORT)
            .await
            .unwrap();
        assert_eq!(c.registration, Registration::Dcr, "{s:?}");
        assert_eq!(c.client_id, format!("mcp-client-{}", i + 1), "{s:?}");
        assert_eq!(c.redirect_uri, redirect(PORT), "{s:?}");
        assert_eq!(registrations(&mock), i as u64 + 1, "{s:?}");
    }
    assert_eq!(reusable_port(Some(&cases[0]), AS), None);
    assert_eq!(reusable_port(Some(&cases[2]), AS), Some(PORT + 1));
    assert_eq!(reusable_port(Some(&cases[3]), AS), None);
    assert_eq!(reusable_port(None, AS), None);
    // Only the loopback form this module writes gives a port.
    for uri in [
        "http://127.0.0.1:0/callback",
        "http://127.0.0.1:+80/callback",
        "http://127.0.0.1:080/callback",
        "http://localhost:8080/callback",
        "http://127.0.0.1:8080/other",
        "http://127.0.0.1:70000/callback",
        "https://127.0.0.1:8080/callback",
    ] {
        let s = stored(AS, uri, Registration::Dcr);
        assert_eq!(reusable_port(Some(&s), AS), None, "{uri}");
    }
}

#[tokio::test]
async fn no_way_to_register() {
    let mock = start(McpOAuthConfig {
        dcr: false,
        ..McpOAuthConfig::default()
    });
    let (h, d) = discovered(&mock).await;
    assert!(d.metadata.registration_endpoint.is_none());
    let e = choose_client(&h, &d, None, None, None, PORT)
        .await
        .unwrap_err();
    assert_eq!(e, SignInFail::CannotRegister);
    assert_eq!(
        e.reason("Notes"),
        "Notes does not let PiDroid register. Enter a client ID in the server's settings."
    );
    // A stored client of another port does not help either.
    let s = stored(AS, &redirect(PORT + 1), Registration::Dcr);
    let e = choose_client(&h, &d, None, None, Some(&s), PORT)
        .await
        .unwrap_err();
    assert_eq!(e, SignInFail::CannotRegister);
    assert_eq!(registrations(&mock), 0);
}

/// A registration answer that gives no usable client fails the sign-in with the design's
/// reasons: an OAuth error code as `<host> answered <code>`, any other failure as `HTTP <status>`,
/// and a 2xx without a non-empty `client_id` as not understood.
#[tokio::test]
async fn dcr_bad_answers() {
    let mock = start(McpOAuthConfig::default());
    let (_, base) = discovered(&mock).await;
    let answer = |status: u16, body: &str| {
        vec![vec![
            Step::Status(status),
            Step::Header("content-type", "application/json".into()),
            Step::Chunk(body.as_bytes().to_vec()),
            Step::End,
        ]]
    };
    let cases = [
        (
            answer(400, r#"{"error":"invalid_redirect_uri"}"#),
            SignInFail::Answered {
                host: "as.test".into(),
                code: "invalid_redirect_uri".into(),
            },
        ),
        // A code outside `[a-z_]{1,64}` is not shown.
        (answer(400, r#"{"error":"Bad <b>"}"#), SignInFail::Http(400)),
        (
            answer(403, r#"{"error":"access_denied"}"#),
            SignInFail::Http(403),
        ),
        (answer(500, "oops"), SignInFail::Http(500)),
        (
            answer(201, r#"{"client_id":""}"#),
            SignInFail::NotUnderstood,
        ),
        (answer(201, r#"{"client_id":7}"#), SignInFail::NotUnderstood),
        (answer(201, "<html>"), SignInFail::NotUnderstood),
        // An issued client id follows the preset's rule (D2): at most 256 visible ASCII
        // characters, since it reaches the credential and Settings.
        (
            answer(201, &format!(r#"{{"client_id":"{}"}}"#, "a".repeat(257))),
            SignInFail::NotUnderstood,
        ),
        (
            answer(201, r#"{"client_id":"a b"}"#),
            SignInFail::NotUnderstood,
        ),
        (
            answer(201, r#"{"client_id":"caf\u00e9"}"#),
            SignInFail::NotUnderstood,
        ),
        (
            answer(201, r#"{"client_id":"a\u001bb"}"#),
            SignInFail::NotUnderstood,
        ),
    ];
    for (route, want) in cases {
        let scripted = ScriptedServer::start(vec![("/oauth/register", route)]).await;
        let http = Arc::new(AuthHttp::new(vec![(AS.into(), scripted.origin())], vec![]));
        let mut h = http.discovered(AuthScope {
            server_origin: MCP.into(),
            local_network: false,
        });
        h.allow(base.metadata.registration_endpoint.as_ref().unwrap());
        let e = choose_client(&h, &base, None, None, None, PORT)
            .await
            .unwrap_err();
        assert_eq!(e, want);
        assert_eq!(scripted.requests().len(), 1);
    }
    // 256 visible characters are a client id.
    let long = "a".repeat(256);
    let route = answer(201, &format!(r#"{{"client_id":"{long}"}}"#));
    let scripted = ScriptedServer::start(vec![("/oauth/register", route)]).await;
    let http = Arc::new(AuthHttp::new(vec![(AS.into(), scripted.origin())], vec![]));
    let mut h = http.discovered(AuthScope {
        server_origin: MCP.into(),
        local_network: false,
    });
    h.allow(base.metadata.registration_endpoint.as_ref().unwrap());
    let c = choose_client(&h, &base, None, None, None, PORT)
        .await
        .unwrap();
    assert_eq!(c.client_id, long);
}

/// D1: the build's CIMD URL is unset, so MCP sign-ins register; test-hooks builds override it.
#[test]
fn cimd_url_unset_and_overridable() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::new(
        common::config_without_key(dir.path(), "http://127.0.0.1:1"),
        RecordingPlatform::new(),
    );
    assert_eq!(cfg.mcp_cimd_url(), None);
    cfg.debug_mcp_cimd_url = Some(CIMD.into());
    assert_eq!(cfg.mcp_cimd_url().as_deref(), Some(CIMD));
}
