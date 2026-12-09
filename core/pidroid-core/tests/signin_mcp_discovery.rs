//! Phase 5 Task 5: discovery (design "Discovery", D5; plan P2, P3). Finds an MCP server's
//! protected resource metadata (RFC 9728) and its authorization server's metadata (RFC 8414,
//! OpenID Connect Discovery), against the mock through `https://mcp.test` and `https://as.test`,
//! which the rewrites send to its one origin.

use std::sync::Arc;
use std::time::Duration;

use pidroid_core::egress::auth_http::{AuthHttp, AuthScope};
use pidroid_core::mcp::oauth::discovery::{discover, Discovered, SignInFail};
use pidroid_core::mcp::oauth::rules::{as_metadata_urls, prm_urls, Challenge};
use serde_json::Value;
use test_support::mock_provider::{McpOAuthArm, McpOAuthConfig, Meta, MockProvider, Prm};
use test_support::{ScriptedServer, Step};
use url::Url;

const AS: &str = "https://as.test";
const MCP: &str = "https://mcp.test";
const SERVER: &str = "https://mcp.test/mcp-oauth";
const PRM_PATH: &str = "/.well-known/oauth-protected-resource/mcp-oauth";
const PRM_ROOT: &str = "/.well-known/oauth-protected-resource";
const AS_META: &str = "/.well-known/oauth-authorization-server";

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn http(mock: &MockProvider) -> Arc<AuthHttp> {
    Arc::new(AuthHttp::new(
        vec![(AS.into(), mock.origin()), (MCP.into(), mock.origin())],
        vec![],
    ))
}

fn start(cfg: McpOAuthConfig) -> MockProvider {
    let mock = MockProvider::start(0).unwrap();
    mock.configure_mcp_oauth(cfg);
    mock
}

/// Discovery of `server` through a new `DiscoveredHttp` scoped to `https://mcp.test`.
async fn run_on(
    http: &Arc<AuthHttp>,
    server: &str,
    challenge: Option<&Challenge>,
    step_up_from: Option<&str>,
) -> Result<Discovered, SignInFail> {
    let mut d = http.discovered(AuthScope {
        server_origin: MCP.into(),
        local_network: false,
    });
    discover(&mut d, &url(server), challenge, step_up_from).await
}

async fn run(mock: &MockProvider) -> Result<Discovered, SignInFail> {
    run_on(&http(mock), SERVER, None, None).await
}

fn paths(mock: &MockProvider) -> Vec<String> {
    mock.mcp_oauth_counts().metadata_paths
}

fn challenge_scope(scope: &str) -> Challenge {
    Challenge {
        bearer: true,
        scope: Some(scope.into()),
        ..Challenge::default()
    }
}

#[tokio::test]
async fn prm_at_path() {
    let mock = start(McpOAuthConfig::default());
    let d = run(&mock).await.unwrap();
    assert_eq!(d.issuer, AS);
    assert_eq!(d.metadata.issuer, AS);
    assert_eq!(d.resource, SERVER);
    assert_eq!(
        d.metadata.authorization_endpoint.as_str(),
        "https://as.test/oauth/authorize"
    );
    assert_eq!(
        d.metadata.token_endpoint.as_str(),
        "https://as.test/oauth/token"
    );
    assert_eq!(
        d.metadata.registration_endpoint.as_ref().map(Url::as_str),
        Some("https://as.test/oauth/register")
    );
    assert_eq!(
        d.metadata.token_auth_methods.as_deref(),
        Some(&["none".to_owned()][..])
    );
    assert!(d.metadata.iss_supported);
    assert!(!d.metadata.cimd_supported);
    assert_eq!(paths(&mock), [PRM_PATH, AS_META]);
    // P1's headers on discovery requests.
    let h = mock.mcp_oauth_counts().last_discovery_headers.unwrap();
    assert_eq!(
        h.get("accept").map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        h.get("mcp-protocol-version").map(String::as_str),
        Some("2025-11-25")
    );
}

#[tokio::test]
async fn prm_at_root() {
    let mock = start(McpOAuthConfig {
        prm: Prm::AtRoot,
        ..McpOAuthConfig::default()
    });
    let d = run(&mock).await.unwrap();
    assert_eq!(d.resource, SERVER);
    // The path candidate first; its 404 is a miss.
    assert_eq!(paths(&mock), [PRM_PATH, PRM_ROOT, AS_META]);
}

#[tokio::test]
async fn challenge_prm_first() {
    let mock = start(McpOAuthConfig {
        prm: Prm::AtRoot,
        ..McpOAuthConfig::default()
    });
    let challenge = Challenge {
        bearer: true,
        resource_metadata: Some(url(&format!("{MCP}{PRM_ROOT}"))),
        ..Challenge::default()
    };
    let d = run_on(&http(&mock), SERVER, Some(&challenge), None)
        .await
        .unwrap();
    assert_eq!(d.issuer, AS);
    // The challenged URL is the only PRM request.
    assert_eq!(paths(&mock), [PRM_ROOT, AS_META]);
}

#[tokio::test]
async fn no_prm_uses_origin() {
    let mock = start(McpOAuthConfig {
        prm: Prm::None,
        as_origin: MCP.into(),
        ..McpOAuthConfig::default()
    });
    let d = run(&mock).await.unwrap();
    // P2: the origin without a trailing slash.
    assert_eq!(d.issuer, MCP);
    assert_eq!(d.metadata.issuer, MCP);
    // The canonical resource is sent anyway (SPEC/index.mdx L252).
    assert_eq!(d.resource, SERVER);
    assert_eq!(d.prm_scopes, None);
    assert_eq!(paths(&mock), [PRM_PATH, PRM_ROOT, AS_META]);
}

#[tokio::test]
async fn no_prm_and_no_metadata() {
    // Every PRM candidate misses and the origin has no metadata either (the mock's metadata
    // answers only at the issuer path `/t`).
    let mock = start(McpOAuthConfig {
        prm: Prm::None,
        issuer_path: Some("/t".into()),
        ..McpOAuthConfig::default()
    });
    let e = run(&mock).await.unwrap_err();
    assert_eq!(e, SignInFail::NoSignInPage);
    assert_eq!(e.reason("files"), "files does not say where to sign in");
    assert_eq!(
        paths(&mock),
        [
            PRM_PATH,
            PRM_ROOT,
            AS_META,
            "/.well-known/openid-configuration"
        ]
    );
}

#[tokio::test]
async fn invalid_prm_fails() {
    let mock = start(McpOAuthConfig {
        prm: Prm::Garbage,
        as_origin: MCP.into(),
        ..McpOAuthConfig::default()
    });
    // P3: no fallback to the origin, although an AS answers there.
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::DetailsInvalid);
    assert_eq!(paths(&mock), [PRM_PATH]);
}

/// A PRM must name an authorization server (`SPEC/authorization-server-discovery.mdx` L13–L15):
/// a missing, `null` or empty `authorization_servers` fails, with no fallback to the origin
/// (P3: only a miss at every candidate falls back), although an AS answers there.
#[tokio::test]
async fn prm_without_authorization_servers_fails() {
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec![]),
        as_origin: MCP.into(),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::DetailsInvalid);
    assert_eq!(paths(&mock), [PRM_PATH]);
    for prm in [
        serde_json::json!({"resource": SERVER}),
        serde_json::json!({"resource": SERVER, "authorization_servers": null}),
    ] {
        let ok = |body: String| {
            vec![vec![
                Step::Status(200),
                Step::Header("content-type", "application/json".into()),
                Step::Chunk(body.into_bytes()),
                Step::End,
            ]]
        };
        let scripted = ScriptedServer::start(vec![
            (PRM_PATH, ok(prm.to_string())),
            (AS_META, ok(serde_json::json!({"issuer": MCP}).to_string())),
        ])
        .await;
        let h = Arc::new(AuthHttp::new(vec![(MCP.into(), scripted.origin())], vec![]));
        let e = run_on(&h, SERVER, None, None).await.unwrap_err();
        assert_eq!(e, SignInFail::DetailsInvalid, "{prm}");
        let seen: Vec<String> = scripted.requests().into_iter().map(|r| r.path).collect();
        assert_eq!(seen, [PRM_PATH], "{prm}");
    }
}

#[tokio::test]
async fn resource_mismatch_fails() {
    for resource in [
        "https://mcp.test/other",
        "https://other.test/mcp-oauth",
        "https://mcp.test/mcp-oauth/deeper",
    ] {
        let mock = start(McpOAuthConfig {
            prm_resource_override: Some(resource.into()),
            ..McpOAuthConfig::default()
        });
        assert_eq!(
            run(&mock).await.unwrap_err(),
            SignInFail::DetailsInvalid,
            "{resource}"
        );
        assert_eq!(paths(&mock), [PRM_PATH], "{resource}");
    }
    // A prefix of the server's path is the server's.
    let mock = start(McpOAuthConfig {
        prm_resource_override: Some(format!("{MCP}/")),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap().resource, "https://mcp.test/");
}

#[tokio::test]
async fn issuer_with_path_order() {
    let issuer = format!("{AS}/t");
    let expected: Vec<String> = as_metadata_urls(&issuer)
        .unwrap()
        .iter()
        .map(|u| u.path().to_owned())
        .collect();
    assert_eq!(expected.len(), 3);
    for (n, mode) in [Meta::Rfc8414, Meta::Oidc, Meta::OidcAppend]
        .into_iter()
        .enumerate()
    {
        let mock = start(McpOAuthConfig {
            issuer_path: Some("/t".into()),
            metadata: mode,
            ..McpOAuthConfig::default()
        });
        let d = run(&mock).await.unwrap();
        assert_eq!(d.issuer, issuer, "{mode:?}");
        assert_eq!(d.metadata.issuer, issuer, "{mode:?}");
        let seen = paths(&mock);
        assert_eq!(seen[0], PRM_PATH, "{mode:?}");
        // Each 404 before the answering URL tries the next, in `as_metadata_urls`' order.
        assert_eq!(seen[1..], expected[..=n], "{mode:?}");
    }
}

#[tokio::test]
async fn issuer_exact() {
    let mock = start(McpOAuthConfig {
        issuer_override: Some(format!("{AS}/")),
        ..McpOAuthConfig::default()
    });
    let e = run(&mock).await.unwrap_err();
    assert_eq!(e, SignInFail::DetailsInvalid);
    assert_eq!(
        e.reason("files"),
        "the sign-in service's details are not valid"
    );
}

#[tokio::test]
async fn pkce_absent_refused() {
    let mock = start(McpOAuthConfig {
        pkce: None,
        ..McpOAuthConfig::default()
    });
    let e = run(&mock).await.unwrap_err();
    assert_eq!(e, SignInFail::NoPkce);
    assert_eq!(
        e.reason("files"),
        "the sign-in service does not support PKCE"
    );
}

#[tokio::test]
async fn pkce_without_s256_refused() {
    let mock = start(McpOAuthConfig {
        pkce: Some(vec!["plain".into()]),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::NoPkce);
}

#[tokio::test]
async fn http_endpoint_refused() {
    let mock = start(McpOAuthConfig {
        token_endpoint_override: Some("http://as.test/oauth/token".into()),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::DetailsInvalid);
}

#[tokio::test]
async fn scope_order() {
    // The challenge's scope first; `offline_access` added because the AS lists it (D11).
    let mock = start(McpOAuthConfig::default());
    let h = http(&mock);
    let c = challenge_scope("mcp.write");
    let d = run_on(&h, SERVER, Some(&c), None).await.unwrap();
    assert_eq!(d.scope.as_deref(), Some("mcp.write offline_access"));
    // Else the PRM's `scopes_supported`.
    let d = run_on(&h, SERVER, None, None).await.unwrap();
    assert_eq!(d.scope.as_deref(), Some("mcp.read offline_access"));
    assert_eq!(
        d.prm_scopes,
        Some(vec!["mcp.read".to_owned(), "offline_access".to_owned()])
    );
    assert_eq!(
        d.metadata.scopes_supported,
        Some(vec!["mcp.read".to_owned(), "offline_access".to_owned()])
    );
    // Without `offline_access` at the AS, nothing is added.
    let mock = start(McpOAuthConfig {
        scopes_supported: vec!["mcp.read".into()],
        ..McpOAuthConfig::default()
    });
    let d = run(&mock).await.unwrap();
    assert_eq!(d.scope.as_deref(), Some("mcp.read"));
    // No scope anywhere: none.
    let mock = start(McpOAuthConfig {
        scopes_supported: vec![],
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap().scope, None);
}

#[tokio::test]
async fn step_up_union() {
    let mock = start(McpOAuthConfig::default());
    let h = http(&mock);
    let c = challenge_scope("mcp.write mcp.read");
    let d = run_on(&h, SERVER, Some(&c), Some("mcp.read offline_access"))
        .await
        .unwrap();
    assert_eq!(
        d.scope.as_deref(),
        Some("mcp.read offline_access mcp.write")
    );
    // A step-up without a challenged scope falls through to the PRM's, as pi-mcp's `||` does.
    let d = run_on(&h, SERVER, None, Some("mcp.admin")).await.unwrap();
    assert_eq!(d.scope.as_deref(), Some("mcp.read offline_access"));
}

#[tokio::test]
async fn oversized_and_garbage_answers() {
    // A 65 KiB PRM.
    let mock = start(McpOAuthConfig {
        oversize_prm: true,
        ..McpOAuthConfig::default()
    });
    let e = run(&mock).await.unwrap_err();
    assert_eq!(e, SignInFail::NotUnderstood);
    assert_eq!(e.reason("files"), "the answer was not understood");
    // AS metadata that is not JSON.
    let mock = start(McpOAuthConfig {
        metadata_garbage: true,
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::NotUnderstood);
    // A stalled metadata route.
    let mock = start(McpOAuthConfig::default());
    mock.arm_mcp_oauth(McpOAuthArm::StallMetadata(Duration::from_secs(3)));
    let h = Arc::new(
        AuthHttp::new(
            vec![(AS.into(), mock.origin()), (MCP.into(), mock.origin())],
            vec![],
        )
        .with_mcp_timeouts(Duration::from_millis(500), Duration::from_secs(30)),
    );
    let e = run_on(&h, SERVER, None, None).await.unwrap_err();
    assert_eq!(e, SignInFail::TimedOut);
    assert_eq!(e.reason("files"), "timed out");
}

#[tokio::test]
async fn private_as_refused() {
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec!["https://10.0.0.1/".into()]),
        ..McpOAuthConfig::default()
    });
    let e = run(&mock).await.unwrap_err();
    assert_eq!(e, SignInFail::NotContacted);
    assert_eq!(
        e.reason("files"),
        "files points to an address PiDroid does not contact"
    );
    assert_eq!(paths(&mock), [PRM_PATH]);
    // An http AS too.
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec!["http://as.test".into()]),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::NotContacted);
    assert_eq!(paths(&mock), [PRM_PATH]);
}

/// Controller ruling 1: a URL with userinfo is never requested or kept, so reqwest never turns it
/// into an `Authorization: Basic` header and no `resource` or endpoint carries it.
#[tokio::test]
async fn userinfo_refused() {
    // The server URL.
    let mock = start(McpOAuthConfig::default());
    let e = run_on(&http(&mock), "https://u:p@mcp.test/mcp-oauth", None, None)
        .await
        .unwrap_err();
    assert_eq!(e, SignInFail::NotContacted);
    assert!(paths(&mock).is_empty());
    // A challenged PRM URL.
    let challenge = Challenge {
        bearer: true,
        resource_metadata: Some(url(&format!("https://u:p@mcp.test{PRM_PATH}"))),
        ..Challenge::default()
    };
    let e = run_on(&http(&mock), SERVER, Some(&challenge), None)
        .await
        .unwrap_err();
    assert_eq!(e, SignInFail::NotContacted);
    assert!(paths(&mock).is_empty());
    assert!(mock.mcp_oauth_counts().last_discovery_headers.is_none());
    // A listed authorization server.
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec!["https://u:p@as.test".into()]),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::NotContacted);
    assert_eq!(paths(&mock), [PRM_PATH]);
    // A metadata endpoint.
    let mock = start(McpOAuthConfig {
        token_endpoint_override: Some("https://u:p@as.test/oauth/token".into()),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::DetailsInvalid);
    // No discovery request carried a credential.
    let h = mock.mcp_oauth_counts().last_discovery_headers.unwrap();
    assert!(!h.contains_key("authorization"));
}

/// Controller ruling 2: an issuer whose metadata URLs would leave its origin is refused before
/// any metadata request. Path `//evil.test/x` makes the third `as_metadata_urls` candidate
/// scheme-relative.
#[tokio::test]
async fn issuer_metadata_urls_stay_on_origin() {
    let issuer = "https://as.test//evil.test/x";
    let urls = as_metadata_urls(issuer).unwrap();
    assert_eq!(urls[2].host_str(), Some("evil.test"));
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec![issuer.into()]),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::DetailsInvalid);
    assert_eq!(paths(&mock), [PRM_PATH]);
}

fn vector(case: &str) -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/mcp-oauth-vectors.json"
    ))
    .unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    v["differences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["case"] == case)
        .unwrap_or_else(|| panic!("no vector {case}"))
        .clone()
}

/// Controller ruling 3: the vector row `invalid-prm` (pi-mcp falls back to the origin) fails
/// discovery itself (P3).
#[tokio::test]
async fn vector_invalid_prm() {
    let row = vector("invalid-prm");
    assert_eq!(row["pidroid"], "error");
    let server = url(row["input"]["server"].as_str().unwrap());
    let prm = row["input"]["prm"].to_string();
    let candidates = prm_urls(&server, None);
    // Every PRM candidate answers the row's document; an AS on the origin would answer too.
    let routes: Vec<(&'static str, Vec<Vec<Step>>)> = candidates
        .iter()
        .map(|u| &*Box::leak(u.path().to_owned().into_boxed_str()))
        .chain([AS_META])
        .map(|p| {
            let body = if p == AS_META {
                serde_json::json!({"issuer": "https://mcp.test"}).to_string()
            } else {
                prm.clone()
            };
            (
                p,
                vec![vec![
                    Step::Status(200),
                    Step::Header("content-type", "application/json".into()),
                    Step::Chunk(body.into_bytes()),
                    Step::End,
                ]],
            )
        })
        .collect();
    let scripted = ScriptedServer::start(routes).await;
    let h = Arc::new(AuthHttp::new(vec![(MCP.into(), scripted.origin())], vec![]));
    let e = run_on(&h, server.as_str(), None, None).await.unwrap_err();
    assert_eq!(e, SignInFail::DetailsInvalid);
    let seen: Vec<String> = scripted.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(seen, [candidates[0].path()]);
}

/// Controller ruling 3: the vector row `issuer-trailing-slash` (pi-mcp trims one slash) is a
/// mismatch under discovery's exact issuer match, not only under `check_iss`.
#[tokio::test]
async fn vector_issuer_trailing_slash() {
    let row = vector("issuer-trailing-slash");
    assert_eq!(row["pidroid"], "mismatch");
    let expected = row["input"]["expected"].as_str().unwrap();
    let issuer = row["input"]["issuer"].as_str().unwrap();
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec![expected.into()]),
        issuer_override: Some(issuer.into()),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::DetailsInvalid);
    // The other way round too: listed with the slash, issued without.
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec![issuer.into()]),
        issuer_override: Some(expected.into()),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap_err(), SignInFail::DetailsInvalid);
    // Identical strings pass.
    let mock = start(McpOAuthConfig {
        authorization_servers_override: Some(vec![issuer.into()]),
        issuer_override: Some(issuer.into()),
        ..McpOAuthConfig::default()
    });
    assert_eq!(run(&mock).await.unwrap().issuer, issuer);
}

#[test]
fn reasons() {
    let s = "files";
    for (fail, text) in [
        (
            SignInFail::NoSignInPage,
            "files does not say where to sign in",
        ),
        (
            SignInFail::DetailsInvalid,
            "the sign-in service's details are not valid",
        ),
        (
            SignInFail::NoPkce,
            "the sign-in service does not support PKCE",
        ),
        (
            SignInFail::NotContacted,
            "files points to an address PiDroid does not contact",
        ),
        (
            SignInFail::CannotRegister,
            "files does not let PiDroid register. Enter a client ID in the server's settings.",
        ),
        (
            SignInFail::OtherService,
            "the answer came from another sign-in service",
        ),
        (
            SignInFail::Answered {
                host: "as.test".into(),
                code: "invalid_grant".into(),
            },
            "as.test answered invalid_grant",
        ),
        (SignInFail::Http(503), "HTTP 503"),
        (SignInFail::TimedOut, "timed out"),
        (SignInFail::NotUnderstood, "the answer was not understood"),
        (SignInFail::Network, "the network failed"),
        (SignInFail::Cancelled, "cancelled"),
    ] {
        assert_eq!(fail.reason(s), text);
    }
}
