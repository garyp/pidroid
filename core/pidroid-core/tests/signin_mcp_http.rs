//! Phase 5 Task 3: `AuthHttp::discovered`, the sign-in client for origins found at runtime
//! (design "Auth requests and SSRF", D9): https only, public addresses only (no `localhost`
//! exception, IP literals checked), allowed origins only, no redirects, 64 KiB answers, 15 s per
//! request and a budget per instance (preflight F30). Every test runs against the mock through
//! `https://as.test` (and `https://mcp.test`), which the rewrites send to its one origin.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pidroid_core::egress::auth_http::{AuthBody, AuthHttp, AuthHttpError, AuthScope};
use test_support::mock_provider::MockProvider;
use url::Url;

const AS: &str = "https://as.test";
const MCP: &str = "https://mcp.test";
const AS_META: &str = "https://as.test/.well-known/oauth-authorization-server";
const PRM: &str = "https://mcp.test/.well-known/oauth-protected-resource/mcp-oauth";

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

/// `https://as.test` and `https://mcp.test` rewritten to the mock, plus `extra` rewrites.
fn http_with(
    mock: &MockProvider,
    extra: Vec<(String, String)>,
    dns: Vec<(String, IpAddr)>,
) -> AuthHttp {
    let mut rewrites = vec![(AS.into(), mock.origin()), (MCP.into(), mock.origin())];
    rewrites.extend(extra);
    AuthHttp::new(rewrites, dns)
}

fn http(mock: &MockProvider) -> Arc<AuthHttp> {
    Arc::new(http_with(mock, vec![], vec![]))
}

fn scope(server_origin: &str, local_network: bool) -> AuthScope {
    AuthScope {
        server_origin: server_origin.into(),
        local_network,
    }
}

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

/// Whether the mock saw no discovery request or edge-route request at all.
fn mock_saw_nothing(mock: &MockProvider) -> bool {
    let c = mock.mcp_oauth_counts();
    c.metadata_paths.is_empty() && c.last_discovery_headers.is_none()
}

#[tokio::test]
async fn refuses_http() {
    let mock = MockProvider::start(0).unwrap();
    let mut d = http(&mock).discovered(scope(MCP, false));
    d.allow(&url("http://as.test/"));
    d.allow(&url(AS));
    let e = d.get_json("http://as.test/x").await.unwrap_err();
    assert_eq!(e, AuthHttpError::NotPublic);
    assert_eq!(
        e.to_string(),
        "points to an address PiDroid does not contact"
    );
    let e = d
        .post(
            "http://as.test/oauth/token",
            AuthBody::Form(vec![("a", "b".into())]),
        )
        .await
        .unwrap_err();
    assert_eq!(e, AuthHttpError::NotPublic);
    // Not even loopback.
    let e = d.get_json("http://127.0.0.1:1/x").await.unwrap_err();
    assert_eq!(e, AuthHttpError::NotPublic);
    assert!(mock_saw_nothing(&mock));
    assert_eq!(mock.mcp_oauth_counts().exchanges, 0);
}

#[tokio::test]
async fn refuses_private_targets() {
    let mock = MockProvider::start(0).unwrap();
    let h = Arc::new(http_with(
        &mock,
        vec![],
        vec![
            ("lan.test".into(), ip("192.168.1.2")),
            ("localhost".into(), ip("127.0.0.1")),
        ],
    ));
    let mut d = h.discovered(scope(MCP, false));
    for target in [
        "https://localhost/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://10.0.0.1/",
        "https://169.254.169.254/",
        "https://[::ffff:10.0.0.1]/",
        "https://lan.test/",
    ] {
        d.allow(&url(target));
        let start = Instant::now();
        let e = d.get_json(target).await.unwrap_err();
        assert_eq!(e, AuthHttpError::NotPublic, "{target}");
        let e = d.post(target, AuthBody::Form(vec![])).await.unwrap_err();
        assert_eq!(e, AuthHttpError::NotPublic, "{target}");
        // Refused before any connection: no connect timeout was waited out.
        assert!(start.elapsed() < Duration::from_secs(5), "{target}");
    }
    assert!(mock_saw_nothing(&mock));
}

#[tokio::test]
async fn origin_not_allowed_until_allowed() {
    let mock = MockProvider::start(0).unwrap();
    let mut d = http(&mock).discovered(scope(MCP, false));
    // Nothing is allowed at first, not even the server's own origin (F30: the exchange's
    // instance allows only the token endpoint's origin).
    for target in [AS_META, PRM] {
        let e = d.get_json(target).await.unwrap_err();
        assert_eq!(e, AuthHttpError::OriginNotAllowed, "{target}");
        assert_eq!(e.to_string(), "the address is not an auth server");
    }
    let e = d
        .post(
            "https://as.test/oauth/register",
            AuthBody::Json(serde_json::json!({})),
        )
        .await
        .unwrap_err();
    assert_eq!(e, AuthHttpError::OriginNotAllowed);
    assert!(mock_saw_nothing(&mock));
    assert_eq!(mock.mcp_oauth_counts().registrations, 0);

    // Allowing a URL allows its origin, whatever its path.
    d.allow(&url("https://as.test/some/issuer/path"));
    let a = d.get_json(AS_META).await.unwrap();
    assert_eq!(a.status, 200);
    let meta: serde_json::Value = serde_json::from_slice(&a.body).unwrap();
    assert_eq!(meta["issuer"], AS);
    // `mcp.test` is still not allowed.
    let e = d.get_json(PRM).await.unwrap_err();
    assert_eq!(e, AuthHttpError::OriginNotAllowed);
    // Another port on the same host is another origin.
    let e = d.get_json("https://as.test:8443/x").await.unwrap_err();
    assert_eq!(e, AuthHttpError::OriginNotAllowed);
    assert_eq!(
        mock.mcp_oauth_counts().metadata_paths,
        vec!["/.well-known/oauth-authorization-server".to_string()]
    );
}

/// Controller ruling (Task 5): a URL with userinfo is refused on every request, so reqwest never
/// turns an attacker-chosen `user:pass@` into an `Authorization: Basic` header.
#[tokio::test]
async fn refuses_userinfo() {
    let mock = MockProvider::start(0).unwrap();
    let mut d = http(&mock).discovered(scope(MCP, false));
    d.allow(&url(AS));
    for target in [
        "https://user:pass@as.test/.well-known/oauth-authorization-server",
        "https://user@as.test/.well-known/oauth-authorization-server",
        "https://:pass@as.test/.well-known/oauth-authorization-server",
    ] {
        let e = d.get_json(target).await.unwrap_err();
        assert_eq!(e, AuthHttpError::NotPublic, "{target}");
        let e = d
            .post(target, AuthBody::Form(vec![("a", "b".into())]))
            .await
            .unwrap_err();
        assert_eq!(e, AuthHttpError::NotPublic, "{target}");
    }
    assert!(mock_saw_nothing(&mock));
    // The same URL without userinfo goes through.
    assert_eq!(d.get_json(AS_META).await.unwrap().status, 200);
}

#[tokio::test]
async fn no_redirects() {
    let mock = MockProvider::start(0).unwrap();
    let mut d = http(&mock).discovered(scope(MCP, false));
    d.allow(&url(AS));
    let a = d
        .get_json("https://as.test/oauth/test/redirect")
        .await
        .unwrap();
    assert_eq!(a.status, 302);
    // The `location` (the AS metadata) was never requested.
    assert!(mock.mcp_oauth_counts().metadata_paths.is_empty());
}

#[tokio::test]
async fn answer_cap() {
    let mock = MockProvider::start(0).unwrap();
    let mut d = http(&mock).discovered(scope(MCP, false));
    d.allow(&url(AS));
    let e = d
        .get_json("https://as.test/oauth/test/big")
        .await
        .unwrap_err();
    assert_eq!(e, AuthHttpError::TooLarge);
    assert_eq!(e.to_string(), "the answer was not understood");
}

#[tokio::test]
async fn per_request_timeout() {
    let mock = MockProvider::start(0).unwrap();
    let h = Arc::new(
        http_with(&mock, vec![], vec![])
            .with_mcp_timeouts(Duration::from_millis(200), Duration::from_millis(500)),
    );
    let mut d = h.discovered(scope(MCP, false));
    d.allow(&url(AS));
    let start = Instant::now();
    let e = d
        .get_json("https://as.test/oauth/test/stall?ms=3000")
        .await
        .unwrap_err();
    assert_eq!(e, AuthHttpError::Timeout);
    assert_eq!(e.to_string(), "timed out");
    assert!(
        start.elapsed() < Duration::from_millis(1500),
        "{:?}",
        start.elapsed()
    );
    // The budget is not spent yet: the next request goes out and is answered.
    let a = d.get_json(AS_META).await.unwrap();
    assert_eq!(a.status, 200);
}

#[tokio::test]
async fn budget_spent() {
    let mock = MockProvider::start(0).unwrap();
    let h = Arc::new(
        http_with(&mock, vec![], vec![])
            .with_mcp_timeouts(Duration::from_millis(200), Duration::from_millis(500)),
    );
    let mut d = h.discovered(scope(MCP, false));
    d.allow(&url(AS));
    assert_eq!(d.get_json(AS_META).await.unwrap().status, 200);
    // Two stalled requests time out at 200 ms each; the third has only what is left.
    for _ in 0..3 {
        let e = d
            .get_json("https://as.test/oauth/test/stall?ms=3000")
            .await
            .unwrap_err();
        assert_eq!(e, AuthHttpError::Timeout);
    }
    // The budget is spent: a fast request is refused without being sent.
    let e = d.get_json(AS_META).await.unwrap_err();
    assert_eq!(e, AuthHttpError::Timeout);
    let e = d
        .post(
            "https://as.test/oauth/register",
            AuthBody::Json(serde_json::json!({})),
        )
        .await
        .unwrap_err();
    assert_eq!(e, AuthHttpError::Timeout);
    let counts = mock.mcp_oauth_counts();
    assert_eq!(
        counts.metadata_paths.len(),
        1,
        "{:?}",
        counts.metadata_paths
    );
    assert_eq!(counts.registrations, 0);

    // The budget is per instance (F30): a new one has its own.
    let mut fresh = h.discovered(scope(MCP, false));
    fresh.allow(&url(AS));
    assert_eq!(fresh.get_json(AS_META).await.unwrap().status, 200);
}

#[tokio::test]
async fn local_network_own_origin_only() {
    let mock = MockProvider::start(0).unwrap();
    // Both names reach the mock through `localhost`, which resolves to loopback: a private
    // address the strict resolver drops whatever the name.
    let port = Url::parse(&mock.origin()).unwrap().port().unwrap();
    let via_localhost = format!("http://localhost:{port}");
    let h = Arc::new(http_with(
        &mock,
        vec![
            ("https://lan.test".into(), via_localhost.clone()),
            ("https://other.test".into(), via_localhost),
            ("https://10.9.8.7".into(), mock.origin()),
        ],
        vec![("localhost".into(), ip("127.0.0.1"))],
    ));
    let lan_prm = "https://lan.test/.well-known/oauth-protected-resource/mcp-oauth";
    let other_prm = "https://other.test/.well-known/oauth-protected-resource/mcp-oauth";

    let mut d = h.discovered(scope("https://lan.test", true));
    d.allow(&url("https://lan.test/mcp"));
    d.allow(&url("https://other.test/"));
    // The server's own origin, resolving to a private address, is reached.
    let a = d.get_json(lan_prm).await.unwrap();
    assert_eq!(a.status, 200);
    assert_eq!(mock.mcp_oauth_counts().metadata_paths.len(), 1);
    // Another origin resolving to one is refused.
    let e = d.get_json(other_prm).await.unwrap_err();
    assert_eq!(e, AuthHttpError::NotPublic);
    assert_eq!(mock.mcp_oauth_counts().metadata_paths.len(), 1);

    // Without the flag, the server's own origin is refused too.
    let mut strict = h.discovered(scope("https://lan.test", false));
    strict.allow(&url("https://lan.test/"));
    let e = strict.get_json(lan_prm).await.unwrap_err();
    assert_eq!(e, AuthHttpError::NotPublic);
    assert_eq!(mock.mcp_oauth_counts().metadata_paths.len(), 1);

    // A local-network server named by a private IP literal: its own origin is reached with the
    // flag (D9 lifts the address filter for that one origin), refused without it.
    let ip_prm = "https://10.9.8.7/.well-known/oauth-protected-resource/mcp-oauth";
    let mut d = h.discovered(scope("https://10.9.8.7", true));
    d.allow(&url(ip_prm));
    assert_eq!(d.get_json(ip_prm).await.unwrap().status, 200);
    let mut strict = h.discovered(scope("https://10.9.8.7", false));
    strict.allow(&url(ip_prm));
    assert_eq!(
        strict.get_json(ip_prm).await.unwrap_err(),
        AuthHttpError::NotPublic
    );
    // https is still required on the server's own origin.
    let mut d = h.discovered(scope("http://lan.test", true));
    d.allow(&url("http://lan.test/"));
    assert_eq!(
        d.get_json("http://lan.test/x").await.unwrap_err(),
        AuthHttpError::NotPublic
    );
    assert_eq!(mock.mcp_oauth_counts().metadata_paths.len(), 2);
}

#[tokio::test]
async fn discovery_headers() {
    let mock = MockProvider::start(0).unwrap();
    let mut d = http(&mock).discovered(scope(MCP, false));
    d.allow(&url(MCP));
    assert_eq!(d.get_json(PRM).await.unwrap().status, 200);
    let h = mock
        .mcp_oauth_counts()
        .last_discovery_headers
        .expect("headers recorded");
    assert_eq!(
        h.get("accept").map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        h.get("mcp-protocol-version").map(String::as_str),
        Some("2025-11-25")
    );
    for absent in ["authorization", "cookie", "user-agent"] {
        assert!(!h.contains_key(absent), "{absent}: {h:?}");
    }
}
