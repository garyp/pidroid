//! Model routes decide reach and metering in egress (plan 2g Task 2, spec "Model routes and
//! egress"): a hop matching a route is authorized by `model:<provider>` (no `net:`), any hop
//! to a route's origin is metered, a route's local-network opening is for its own hops only,
//! and every redirect hop is checked again against the routes current then.

use crate::common;

use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use common::{grant, keyed_row, net, shared_rows};
use pidroid_core::broker::capability::{Defaults, Mode};
use pidroid_core::broker::Request;
use pidroid_core::broker::{ApprovalAnswer, Broker, GateVerdict, GrantScope, SystemClock};
use pidroid_core::egress::routes::{EgressRoutes, ModelRoute};
use pidroid_core::egress::{AuthSlot, Egress, EgressConfig, EgressSecrets, SecretBinding};
use pidroid_core::ext::{ExtKey, ExtOrigin, ExtProviderDecl};
use pidroid_core::gateway::{BudgetLimits, ModelBudget};
use pidroid_core::policy::{AuditKind, PolicyStore, RecordingSink};
use pidroid_core::providers::extension::ExtProvider;
use pidroid_core::providers::registry::Registry;
use pidroid_core::providers::{builtin, builtin_binding, builtin_route, secret_name};
use pidroid_core::runtime::{RuntimeHandle, RuntimeLimits};
use pidroid_core::secrets::{CredentialKind, CredentialState};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const KEY: &str = "test-key";
/// The custom provider of these tests, on a rewritten origin.
const CUSTOM: &str = "custom-x";
const CUSTOM_ORIGIN: &str = "https://custom.test";

/// A custom route: `prefix` on [`CUSTOM_ORIGIN`], `GET` and `POST`.
fn custom_route(prefix: &str) -> ModelRoute {
    ModelRoute {
        tool: false,
        provider: CUSTOM.into(),
        origin: CUSTOM_ORIGIN.into(),
        path_prefix: Some(prefix.into()),
        methods: Some(vec!["GET".into(), "POST".into()]),
        local_network: false,
    }
}

/// The route of the keyed built-in row (Decision 12), or `None` when no row ships.
fn keyed_route() -> Option<ModelRoute> {
    let row = keyed_row()?;
    let route = builtin_route(builtin(&row.id).expect("the fixture row is a Rust row"));
    Some(route.expect("a built-in row has a route"))
}

/// `provider`'s key (the secret `provider-<provider>`) in `authorization: Bearer`, bound to
/// `origin`.
fn key_binding(provider: &str, origin: &str) -> (SecretBinding, String) {
    (
        SecretBinding {
            name: secret_name(provider),
            origins: vec![origin.into()],
            auths: vec![AuthSlot {
                user: None,
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }],
            method: "api_key".into(),
        },
        KEY.into(),
    )
}

fn placeholder(provider: &str) -> Value {
    json!([[
        "authorization",
        format!("Bearer pidroid-secret:{}", secret_name(provider))
    ]])
}

/// One `fetch_open` and its whole body: `{status, text}`, or `{error}` (the refusal's text).
const FETCH: &str = r#"export async function f(method, url, headers, call) {
  const arg = { method, url, headers, body: null };
  if (call) arg.call = call;
  try {
    const [json] = await __host.fetch_open(JSON.stringify(arg), []);
    const res = JSON.parse(json);
    let text = "";
    for (;;) {
      const [j, bufs] = await __host.fetch_read(JSON.stringify({ id: res.id }), []);
      if (JSON.parse(j).done) break;
      text += String.fromCharCode(...new Uint8Array(bufs[0]));
    }
    return { status: res.status, text };
  } catch (e) {
    return { error: String(e.message) };
  }
}
/** The same request through the global `fetch` shim: `{status}`, or `{error}`. */
export async function g(method, url, headers) {
  try {
    const res = await fetch(url, { method, headers });
    await res.text();
    return { status: res.status };
  } catch (e) {
    return { error: String(e.message) };
  }
}"#;

struct Fixture {
    rt: RuntimeHandle,
    egress: Arc<Egress>,
    broker: Arc<Broker>,
    routes: EgressRoutes,
    budget: Arc<ModelBudget>,
    audit: Arc<RecordingSink>,
}

#[derive(Default)]
struct Setup {
    routes: Vec<ModelRoute>,
    bindings: Vec<(SecretBinding, String)>,
    rewrites: Vec<(String, String)>,
    /// `net:<origin>` allowed `Always`.
    net: Vec<String>,
    /// The broker's provider list (`model:<p>` allowed).
    providers: Vec<String>,
    daily_requests: Option<u64>,
}

async fn fixture(s: Setup) -> Fixture {
    let dir = tempfile::tempdir().unwrap().keep();
    let policy = PolicyStore::open(&dir.join("policy.db")).unwrap();
    let defaults = Defaults {
        model_providers: RwLock::new(Arc::new(s.providers)),
        ..Defaults::default()
    };
    let broker = Broker::new(policy.clone(), defaults, Arc::new(SystemClock));
    for o in &s.net {
        grant(&broker, net(o), Mode::Allow, GrantScope::Always);
    }
    let budget = ModelBudget::new(policy, Arc::new(SystemClock));
    budget
        .set_limits(BudgetLimits {
            daily_requests: s.daily_requests,
            daily_bytes: None,
        })
        .unwrap();
    let routes = EgressRoutes::new(s.routes);
    let audit = Arc::new(RecordingSink::default());
    let egress = Arc::new(Egress::new(EgressConfig {
        secrets: EgressSecrets::new(s.bindings),
        model_routes: routes.clone(),
        origin_rewrites: s.rewrites,
        budget: Some(budget.clone()),
        ..EgressConfig::new(audit.clone(), broker.clone())
    }));
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), egress.clone().host_fns()).unwrap();
    rt.load_module("t", FETCH.into()).await.unwrap();
    Fixture {
        rt,
        egress,
        broker,
        routes,
        budget,
        audit,
    }
}

impl Fixture {
    async fn fetch_as(&self, method: &str, url: &str, headers: Value, call: Option<&str>) -> Value {
        let args = json!([method, url, headers, call]).to_string();
        let out =
            tokio::time::timeout(Duration::from_secs(20), self.rt.call("t", "f", args.into()))
                .await
                .expect("fetch did not finish within 20 s")
                .unwrap();
        serde_json::from_str(&out.json).unwrap()
    }

    async fn fetch(&self, method: &str, url: &str, headers: Value) -> Value {
        self.fetch_as(method, url, headers, None).await
    }

    /// The request through the runtime's global `fetch` (its `Headers` and `Request`), not
    /// `fetch_open` itself.
    async fn shim_fetch(&self, method: &str, url: &str, headers: Value) -> Value {
        let args = json!([method, url, headers]).to_string();
        let out =
            tokio::time::timeout(Duration::from_secs(20), self.rt.call("t", "g", args.into()))
                .await
                .expect("fetch did not finish within 20 s")
                .unwrap();
        serde_json::from_str(&out.json).unwrap()
    }

    /// The `place` of each `PlaceholderRefused` audit row, in order.
    fn refused_places(&self) -> Vec<String> {
        self.audit
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match &e.kind {
                AuditKind::PlaceholderRefused { place, .. } => Some(place.clone()),
                _ => None,
            })
            .collect()
    }

    fn requests(&self) -> u64 {
        self.budget.status().requests
    }

    /// Mints and opens a lease on tool call `task` for reading every page of `origin` ("Allow
    /// this site" once); returns the call's lease token.
    fn lease_net_once(&self, task: &str, origin: &str) -> String {
        let req = [Request::net("GET", &format!("{origin}/")).unwrap()];
        let GateVerdict::Ask { approval_id } = self
            .broker
            .gate(task, None, None, "fetch", &req, None)
            .unwrap()
        else {
            panic!("expected Ask");
        };
        self.broker
            .answer(&approval_id, ApprovalAnswer::AllowSite(GrantScope::Once))
            .unwrap();
        match self
            .broker
            .gate(task, None, None, "fetch", &req, None)
            .unwrap()
        {
            GateVerdict::Allow { lease } => lease,
            v => panic!("expected Allow, got {v:?}"),
        }
    }
}

/// The response's status; panics on a refusal.
fn passed(v: &Value) -> u64 {
    v["status"]
        .as_u64()
        .unwrap_or_else(|| panic!("refused: {v}"))
}

/// Asserts `v` is a refusal `code`, and returns its text.
fn refused(v: &Value, code: &str) -> String {
    let m = v["error"]
        .as_str()
        .unwrap_or_else(|| panic!("not refused: {v}"))
        .to_string();
    assert!(m.starts_with(&format!("{code}:")), "{v}");
    assert!(!m.contains(KEY), "the key leaked into a refusal: {m}");
    m
}

/// The `authorization` values `server` received, in order.
fn authorizations(server: &ScriptedServer) -> Vec<Option<String>> {
    server
        .requests()
        .iter()
        .map(|r| {
            r.headers
                .iter()
                .find(|(k, _)| k == "authorization")
                .map(|(_, v)| v.clone())
        })
        .collect()
}

fn ok(n: usize) -> Vec<Vec<Step>> {
    (0..n)
        .map(|_| vec![Step::Chunk(b"ok".to_vec()), Step::End])
        .collect()
}

#[tokio::test]
async fn builtin_route_needs_no_card_any_path() {
    let Some(route) = keyed_route() else { return };
    let server =
        ScriptedServer::start(vec![("/v1/models", ok(1)), ("/v1/x", ok(1)), ("/x", ok(1))]).await;
    let origin = route.origin.clone();
    let f = fixture(Setup {
        providers: vec![route.provider.clone()],
        bindings: vec![key_binding(&route.provider, &origin)],
        rewrites: vec![(origin.clone(), server.origin())],
        routes: vec![route.clone()],
        ..Setup::default()
    })
    .await;
    let h = placeholder(&route.provider);
    for (method, path) in [("GET", "/v1/models"), ("POST", "/v1/x"), ("DELETE", "/x")] {
        let v = f.fetch(method, &format!("{origin}{path}"), h.clone()).await;
        assert_eq!(passed(&v), 200, "{method} {path}");
        assert_eq!(v["text"], "ok");
    }
    let reqs = server.requests();
    assert_eq!(
        reqs.iter()
            .map(|r| (r.method.as_str(), r.path.as_str()))
            .collect::<Vec<_>>(),
        [("GET", "/v1/models"), ("POST", "/v1/x"), ("DELETE", "/x")]
    );
    assert!(authorizations(&server)
        .iter()
        .all(|a| a.as_deref() == Some("Bearer test-key")));
    assert!(f.broker.pending().unwrap().is_empty(), "no card is filed");
    assert_eq!(f.requests(), 3);

    // The provider off the broker's list: `model:<p>` is denied, nothing is sent.
    let f = fixture(Setup {
        bindings: vec![key_binding(&route.provider, &origin)],
        rewrites: vec![(origin.clone(), server.origin())],
        routes: vec![route.clone()],
        ..Setup::default()
    })
    .await;
    refused(
        &f.fetch("GET", &format!("{origin}/v1/models"), h).await,
        "CapabilityDenied",
    );
    assert_eq!(server.requests().len(), 3);
}

/// A custom-route fixture over `server`: the route `prefix`, the key bound to its origin.
async fn custom(server: &ScriptedServer, route: ModelRoute, extra: Setup) -> Fixture {
    fixture(Setup {
        providers: vec![CUSTOM.into()],
        bindings: vec![key_binding(CUSTOM, CUSTOM_ORIGIN)],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![route],
        ..extra
    })
    .await
}

#[tokio::test]
async fn custom_route_prefix_and_methods() {
    let server =
        ScriptedServer::start(vec![("/v1/models", ok(1)), ("/v1/chat/completions", ok(1))]).await;
    let f = custom(&server, custom_route("/v1/"), Setup::default()).await;
    let h = placeholder(CUSTOM);
    let url = |p: &str| format!("{CUSTOM_ORIGIN}{p}");
    assert_eq!(
        passed(&f.fetch("GET", &url("/v1/models"), h.clone()).await),
        200
    );
    assert_eq!(
        passed(
            &f.fetch("POST", &url("/v1/chat/completions"), h.clone())
                .await
        ),
        200
    );
    for (method, path) in [("PUT", "/v1/x"), ("GET", "/api/delete"), ("GET", "/v1")] {
        // Without the key: an ordinary request, which needs `net:`.
        let v = f.fetch(method, &url(path), json!([])).await;
        let m = refused(&v, "CapabilityRequired");
        assert!(
            m.contains("/net/https/test.custom/"),
            "{method} {path}: {m}"
        );
        // With the key's placeholder: refused before any grant is checked.
        refused(
            &f.fetch(method, &url(path), h.clone()).await,
            "PlaceholderMisuse",
        );
    }
    // Only the two route requests were sent; the refused ones carried no key anywhere.
    assert_eq!(server.requests().len(), 2);
    assert_eq!(
        authorizations(&server),
        [
            Some("Bearer test-key".to_string()),
            Some("Bearer test-key".to_string())
        ]
    );
}

#[tokio::test]
async fn route_prefix_boundary() {
    let u = |p: &str| url::Url::parse(&format!("{CUSTOM_ORIGIN}{p}")).unwrap();
    let r = custom_route("/v1/");
    assert!(r.matches("GET", &u("/v1/chat")));
    assert!(!r.matches("GET", &u("/v10/chat")));
    assert!(!r.matches("GET", &u("/v1")));
    let r = custom_route("/proxy/v1/");
    assert!(r.matches("POST", &u("/proxy/v1/chat/completions")));
    assert!(!r.matches("POST", &u("/proxy/v1x/")));
    assert!(!r.matches("POST", &u("/proxy/v1x/chat")));
    // Origin equality: scheme, host and port.
    assert!(!r.matches(
        "GET",
        &url::Url::parse("http://custom.test/proxy/v1/a").unwrap()
    ));
    assert!(!r.matches(
        "GET",
        &url::Url::parse("https://custom.test:8443/proxy/v1/a").unwrap()
    ));
    assert!(!r.matches(
        "GET",
        &url::Url::parse("https://x.custom.test/proxy/v1/a").unwrap()
    ));

    // Through egress: `/v10/chat` under prefix `/v1/` needs `net:`.
    let server = ScriptedServer::start(vec![("/v10/chat", ok(1))]).await;
    let f = custom(&server, custom_route("/v1/"), Setup::default()).await;
    refused(
        &f.fetch("GET", &format!("{CUSTOM_ORIGIN}/v10/chat"), json!([]))
            .await,
        "CapabilityRequired",
    );
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn encoded_dots_never_match() {
    let r = custom_route("/v1/");
    for path in [
        "/v1/%2e%2e/api/delete",
        "/v1/%2E%2e/x",
        "/v1/a%2Fb",
        "/v1/a%2fb",
        "/v1/a%5Cb",
        "/v1/a%5cb",
        "/v1/../api/delete",
    ] {
        let url = url::Url::parse(&format!("{CUSTOM_ORIGIN}{path}")).unwrap();
        assert!(!r.matches("GET", &url), "{path} -> {}", url.path());
    }

    let server = ScriptedServer::start(vec![("/api/delete", ok(1))]).await;
    let f = custom(&server, custom_route("/v1/"), Setup::default()).await;
    for path in [
        "/v1/%2e%2e/api/delete",
        "/v1/%2E%2e/x",
        "/v1/a%2Fb",
        "/v1/a%5Cb",
        "/v1/../api/delete",
    ] {
        let url = format!("{CUSTOM_ORIGIN}{path}");
        refused(&f.fetch("GET", &url, json!([])).await, "CapabilityRequired");
        refused(
            &f.fetch("GET", &url, placeholder(CUSTOM)).await,
            "PlaceholderMisuse",
        );
    }
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn local_network_route_only() {
    // `llm.lan` resolves to the test server's loopback address, which the SSRF filter blocks
    // as it does 192.168.0.0/16 (the test server cannot listen on a private address here).
    let server = ScriptedServer::start(vec![("/v1/models", ok(1)), ("/other", ok(1))]).await;
    let port = server.origin().rsplit(':').next().unwrap().to_string();
    let origin = format!("http://llm.lan:{port}");
    let route = ModelRoute {
        tool: false,
        provider: CUSTOM.into(),
        origin: origin.clone(),
        path_prefix: Some("/v1/".into()),
        methods: Some(vec!["GET".into(), "POST".into()]),
        local_network: true,
    };
    let f = fixture(Setup {
        providers: vec![CUSTOM.into()],
        routes: vec![route],
        ..Setup::default()
    })
    .await;
    f.egress
        .debug_set_dns("llm.lan", vec!["127.0.0.1".parse::<IpAddr>().unwrap()]);
    let v = f
        .fetch("GET", &format!("{origin}/v1/models"), json!([tag(CUSTOM)]))
        .await;
    assert_eq!(passed(&v), 200);

    // Outside the prefix, `net:` granted Once for this call: the filter applies.
    let call = f.lease_net_once("t1", &origin);
    let v = f
        .fetch_as("GET", &format!("{origin}/other"), json!([]), Some(&call))
        .await;
    let m = refused(&v, "SsrfBlocked");
    assert!(m.contains("llm.lan -> 127.0.0.1"), "{m}");
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn private_address_without_flag_blocked() {
    let server = ScriptedServer::start(vec![("/v1/models", ok(1))]).await;
    let port = server.origin().rsplit(':').next().unwrap().to_string();
    let origin = format!("http://llm.lan:{port}");
    let route = ModelRoute {
        tool: false,
        provider: CUSTOM.into(),
        origin: origin.clone(),
        path_prefix: Some("/v1/".into()),
        methods: Some(vec!["GET".into(), "POST".into()]),
        local_network: false,
    };
    let f = fixture(Setup {
        providers: vec![CUSTOM.into()],
        routes: vec![route],
        ..Setup::default()
    })
    .await;
    f.egress
        .debug_set_dns("llm.lan", vec!["127.0.0.1".parse::<IpAddr>().unwrap()]);
    let v = f
        .fetch("GET", &format!("{origin}/v1/models"), json!([tag(CUSTOM)]))
        .await;
    refused(&v, "SsrfBlocked");
    assert!(server.requests().is_empty());
}

/// A keyless custom route under a budget of `limit` requests a day.
async fn keyless(server: &ScriptedServer, limit: u64) -> Fixture {
    fixture(Setup {
        providers: vec![CUSTOM.into()],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![custom_route("/v1/")],
        daily_requests: Some(limit),
        ..Setup::default()
    })
    .await
}

#[tokio::test]
async fn keyless_route_metered() {
    let server = ScriptedServer::start(vec![("/v1/models", ok(2))]).await;
    let f = keyless(&server, 2).await;
    for n in 1..=2 {
        let v = f
            .fetch(
                "GET",
                &format!("{CUSTOM_ORIGIN}/v1/models"),
                json!([tag(CUSTOM)]),
            )
            .await;
        assert_eq!(passed(&v), 200);
        assert_eq!(f.requests(), n);
    }
    assert_eq!(authorizations(&server), [None, None]);
}

#[tokio::test]
async fn route_requests_refused_at_cap() {
    let server = ScriptedServer::start(vec![("/v1/models", ok(3))]).await;
    let f = keyless(&server, 2).await;
    let url = format!("{CUSTOM_ORIGIN}/v1/models");
    let h = json!([tag(CUSTOM)]);
    assert_eq!(passed(&f.fetch("GET", &url, h.clone()).await), 200);
    assert_eq!(passed(&f.fetch("POST", &url, h.clone()).await), 200);
    refused(&f.fetch("GET", &url, h).await, "BudgetExceeded");
    assert_eq!(server.requests().len(), 2);
    assert_eq!(f.requests(), 2);
}

#[tokio::test]
async fn outside_route_on_provider_origin_metered() {
    let server = ScriptedServer::start(vec![("/api/x", ok(1)), ("/v1/models", ok(1))]).await;
    let f = custom(
        &server,
        custom_route("/v1/"),
        Setup {
            net: vec![CUSTOM_ORIGIN.into()],
            ..Setup::default()
        },
    )
    .await;
    assert_eq!(
        passed(
            &f.fetch("GET", &format!("{CUSTOM_ORIGIN}/api/x"), json!([]))
                .await
        ),
        200
    );
    assert_eq!(f.requests(), 1);

    // Another origin, `net:`-granted, is not metered.
    let other = ScriptedServer::start(vec![("/x", ok(1))]).await;
    let o = other.origin();
    let f = fixture(Setup {
        net: vec![o.clone()],
        routes: vec![custom_route("/v1/")],
        ..Setup::default()
    })
    .await;
    assert_eq!(
        passed(&f.fetch("GET", &format!("{o}/x"), json!([])).await),
        200
    );
    assert_eq!(f.requests(), 0);
}

#[tokio::test]
async fn route_redirect_rechecked() {
    // Same origin, out of the route: the redirect hop needs `net:`.
    let server = ScriptedServer::start(vec![
        ("/v1/a", vec![vec![Step::Redirect(307, "/api/b".into())]]),
        ("/api/b", ok(1)),
    ])
    .await;
    let f = custom(&server, custom_route("/v1/"), Setup::default()).await;
    let v = f
        .fetch(
            "POST",
            &format!("{CUSTOM_ORIGIN}/v1/a"),
            placeholder(CUSTOM),
        )
        .await;
    let m = refused(&v, "CapabilityRequired");
    assert!(m.contains("/api/b"), "{m}");
    assert_eq!(server.requests().len(), 1);
    assert_eq!(f.requests(), 1);

    // To another origin (`net:`-granted): the key header is dropped there.
    let other = ScriptedServer::start(vec![("/x", ok(1))]).await;
    let server = ScriptedServer::start(vec![(
        "/v1/a",
        vec![vec![Step::Redirect(307, "https://other.test/x".into())]],
    )])
    .await;
    let f = fixture(Setup {
        providers: vec![CUSTOM.into()],
        bindings: vec![key_binding(CUSTOM, CUSTOM_ORIGIN)],
        rewrites: vec![
            (CUSTOM_ORIGIN.into(), server.origin()),
            ("https://other.test".into(), other.origin()),
        ],
        routes: vec![custom_route("/v1/")],
        net: vec!["https://other.test".into()],
        ..Setup::default()
    })
    .await;
    let v = f
        .fetch(
            "POST",
            &format!("{CUSTOM_ORIGIN}/v1/a"),
            placeholder(CUSTOM),
        )
        .await;
    assert_eq!(passed(&v), 200);
    assert_eq!(
        authorizations(&server),
        [Some("Bearer test-key".to_string())]
    );
    assert_eq!(authorizations(&other), [None]);
    // The first hop only: the other origin is no route's.
    assert_eq!(f.requests(), 1);
}

/// A one-connection-at-a-time HTTP/1.1 server: the first request is answered `307` to
/// `/v1/b` once `release` is notified (after `seen` is), every later one `200 ok`.
async fn held_redirect_server(
    seen: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let paths = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = paths.clone();
    tokio::spawn(async move {
        let mut first = true;
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            loop {
                let mut buf = Vec::new();
                let mut b = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&b[..n]),
                    }
                }
                if buf.is_empty() {
                    break;
                }
                let line = String::from_utf8_lossy(&buf)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string();
                log.lock()
                    .unwrap()
                    .push(line.split(' ').nth(1).unwrap_or("").to_string());
                let resp: &[u8] = if first {
                    first = false;
                    seen.notify_one();
                    release.notified().await;
                    b"HTTP/1.1 307 Temporary Redirect\r\nlocation: /v1/b\r\ncontent-length: 0\r\n\r\n"
                } else {
                    b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok"
                };
                if s.write_all(resp).await.is_err() {
                    break;
                }
            }
        }
    });
    (origin, paths)
}

#[tokio::test]
async fn route_removed_between_hops() {
    for granted in [false, true] {
        let (seen, release) = (
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(tokio::sync::Notify::new()),
        );
        let (mock, paths) = held_redirect_server(seen.clone(), release.clone()).await;
        let f = fixture(Setup {
            providers: vec![CUSTOM.into()],
            rewrites: vec![(CUSTOM_ORIGIN.into(), mock)],
            routes: vec![custom_route("/v1/")],
            net: if granted {
                vec![CUSTOM_ORIGIN.into()]
            } else {
                Vec::new()
            },
            ..Setup::default()
        })
        .await;
        let url = format!("{CUSTOM_ORIGIN}/v1/a");
        let h = json!([tag(CUSTOM)]);
        let (v, ()) = tokio::join!(f.fetch("GET", &url, h), async {
            seen.notified().await;
            // The first hop was sent through the route; it is gone before the second.
            f.routes.replace(vec![]);
            release.notify_one();
        });
        // The redirect hop still names its provider, which has no route now: refused whatever
        // `net:` allows (Phase 2i), never sent by `net:` as an unnamed request.
        let m = refused(&v, "CapabilityDenied");
        assert_eq!(
            m,
            "CapabilityDenied: https://custom.test: provider custom-x is not configured"
        );
        assert_eq!(*paths.lock().unwrap(), ["/v1/a"]);
        assert_eq!(f.refused_places(), ["header:x-pidroid-provider"]);
        // Only the first hop (under the route) was metered.
        assert_eq!(f.requests(), 1, "granted: {granted}");
    }
}

/// Spec "Model routes and egress": a provider's key goes only on its own route. A placeholder
/// for it on any other hop is refused (no `net:` grant changes that), and a key substituted on
/// a route hop is dropped from a redirect hop that leaves the route.
#[tokio::test]
async fn key_only_on_its_route() {
    let server = ScriptedServer::start(vec![
        ("/api/x", ok(2)),
        ("/v1/a", vec![vec![Step::Redirect(307, "/api/b".into())]]),
        ("/api/b", ok(1)),
    ])
    .await;
    let f = custom(
        &server,
        custom_route("/v1/"),
        Setup {
            net: vec![CUSTOM_ORIGIN.into()],
            ..Setup::default()
        },
    )
    .await;
    let url = |p: &str| format!("{CUSTOM_ORIGIN}{p}");
    // Off the route (another path, another method): refused before anything is sent.
    for (method, path) in [("GET", "/api/x"), ("PUT", "/v1/x")] {
        let m = refused(
            &f.fetch(method, &url(path), placeholder(CUSTOM)).await,
            "PlaceholderMisuse",
        );
        assert!(m.contains("pidroid-secret:provider-custom-x"), "{m}");
    }
    assert!(server.requests().is_empty());
    // The same request without the key is an ordinary `net:` request.
    assert_eq!(
        passed(&f.fetch("GET", &url("/api/x"), json!([])).await),
        200
    );

    // A route hop carries the key; its 307 out of the route does not.
    assert_eq!(
        passed(&f.fetch("POST", &url("/v1/a"), placeholder(CUSTOM)).await),
        200
    );
    let reqs = server.requests();
    let paths: Vec<&str> = reqs.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths, ["/api/x", "/v1/a", "/api/b"]);
    assert_eq!(
        authorizations(&server),
        [None, Some("Bearer test-key".to_string()), None]
    );

    // A provider with no route at all: its key goes nowhere.
    let f = fixture(Setup {
        providers: vec![CUSTOM.into()],
        bindings: vec![key_binding(CUSTOM, CUSTOM_ORIGIN)],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        net: vec![CUSTOM_ORIGIN.into()],
        ..Setup::default()
    })
    .await;
    refused(
        &f.fetch("GET", &url("/api/x"), placeholder(CUSTOM)).await,
        "PlaceholderMisuse",
    );
    assert_eq!(server.requests().len(), 3);
}

/// Plan 2g Task 4: a saved custom provider's own route and binding (`CustomProvider::route`,
/// `CustomProvider::binding`, not hand-made ones) carry its key under its base path only. Off
/// the prefix, no route covers the hop, so the key is refused there whatever `net:` allows.
#[tokio::test]
async fn saved_custom_provider_key_only_under_its_prefix() {
    use pidroid_core::providers::custom::CustomProvider;
    let p = CustomProvider {
        name: "x".into(),
        base_url: format!("{CUSTOM_ORIGIN}/v1"),
        local_network: false,
        key: true,
        models: Vec::new(),
    };
    assert_eq!(p.id(), CUSTOM);
    let server =
        ScriptedServer::start(vec![("/v1/chat/completions", ok(1)), ("/api/x", ok(1))]).await;
    let f = fixture(Setup {
        providers: vec![p.id()],
        bindings: vec![(p.binding(), KEY.into())],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![p.route()],
        net: vec![CUSTOM_ORIGIN.into()],
        ..Setup::default()
    })
    .await;
    let url = |path: &str| format!("{CUSTOM_ORIGIN}{path}");
    for (method, path) in [("GET", "/api/x"), ("POST", "/v1"), ("GET", "/v1x/models")] {
        let m = refused(
            &f.fetch(method, &url(path), placeholder(CUSTOM)).await,
            "PlaceholderMisuse",
        );
        assert!(m.contains("pidroid-secret:provider-custom-x"), "{m}");
    }
    assert!(server.requests().is_empty());
    assert_eq!(
        passed(
            &f.fetch("POST", &url("/v1/chat/completions"), placeholder(CUSTOM))
                .await
        ),
        200
    );
    assert_eq!(
        authorizations(&server),
        [Some("Bearer test-key".to_string())]
    );
}

/// Phase 2i (Q3): one request carries the keys of one provider. `custom-p` and `custom-q` share
/// an origin; a request with both keys is refused before anything is sent, whatever its path.
#[tokio::test]
async fn two_providers_keys_refused() {
    let server = ScriptedServer::start(vec![("/p/a", ok(1)), ("/q/a", ok(1))]).await;
    let route = |provider: &str, prefix: &str| ModelRoute {
        tool: false,
        provider: provider.into(),
        ..custom_route(prefix)
    };
    let mut q_key = key_binding("custom-q", CUSTOM_ORIGIN);
    q_key.0.auths = vec![AuthSlot {
        user: None,
        header: "x-api-key".into(),
        prefix: String::new(),
    }];
    let f = fixture(Setup {
        providers: vec!["custom-p".into(), "custom-q".into()],
        bindings: vec![key_binding("custom-p", CUSTOM_ORIGIN), q_key],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![route("custom-p", "/p/"), route("custom-q", "/q/")],
        ..Setup::default()
    })
    .await;
    let url = |p: &str| format!("{CUSTOM_ORIGIN}{p}");
    let p_key = json!(["authorization", "Bearer pidroid-secret:provider-custom-p"]);
    let q_key = json!(["x-api-key", "pidroid-secret:provider-custom-q"]);
    let m = refused(
        &f.fetch("POST", &url("/p/a"), json!([p_key, q_key])).await,
        "PlaceholderMisuse",
    );
    assert!(m.contains("carries the keys of two providers"), "{m}");
    assert!(server.requests().is_empty());
    assert_eq!(f.refused_places(), ["header:x-api-key"]);
    // Each key alone, with its own tag, on its own prefix.
    let p_alone = json!([p_key, ["x-pidroid-provider", "custom-p"]]);
    assert_eq!(passed(&f.fetch("POST", &url("/p/a"), p_alone).await), 200);
    let q_alone = json!([q_key, ["x-pidroid-provider", "custom-q"]]);
    assert_eq!(passed(&f.fetch("POST", &url("/q/a"), q_alone).await), 200);
    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        authorizations(&server),
        [Some("Bearer test-key".into()), None]
    );
    let x_api_key = reqs[1].headers.iter().find(|(k, _)| k == "x-api-key");
    assert_eq!(x_api_key.map(|(_, v)| v.as_str()), Some(KEY));
}

/// Whether `r` carries the provider tag, in any case.
fn has_tag(r: &test_support::Recorded) -> bool {
    r.headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("x-pidroid-provider"))
}

/// Phase 2i (Review Focus 2): the tag is read in any case and never sent; two tags are refused
/// before anything is sent, and audited. Through the runtime's global `fetch` too, whose
/// `Headers` keeps the tag for egress to read.
#[tokio::test]
async fn tag_case_and_repeats() {
    let server = ScriptedServer::start(vec![("/p/a", ok(2))]).await;
    let f = fixture(Setup {
        providers: vec!["custom-p".into()],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![ModelRoute {
            tool: false,
            provider: "custom-p".into(),
            ..custom_route("/p/")
        }],
        ..Setup::default()
    })
    .await;
    let url = format!("{CUSTOM_ORIGIN}/p/a");
    let one = json!([["X-PiDroid-Provider", "custom-p"]]);
    assert_eq!(passed(&f.fetch("POST", &url, one.clone()).await), 200);
    assert_eq!(passed(&f.shim_fetch("POST", &url, one).await), 200);
    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| !has_tag(r)), "the tag was sent");
    assert!(f.refused_places().is_empty());

    let two = json!([
        ["x-pidroid-provider", "custom-p"],
        ["X-PIDROID-PROVIDER", "custom-p"]
    ]);
    let m = refused(
        &f.fetch("POST", &url, two.clone()).await,
        "CapabilityDenied",
    );
    assert_eq!(
        m,
        "CapabilityDenied: https://custom.test: names two providers"
    );
    assert_eq!(server.requests().len(), 2);
    assert_eq!(f.refused_places(), ["header:x-pidroid-provider"]);
    // The shim's `Headers` keeps both (`append`), so egress sees two.
    refused(&f.shim_fetch("POST", &url, two).await, "CapabilityDenied");
    assert_eq!(server.requests().len(), 2);
    assert_eq!(
        f.refused_places(),
        ["header:x-pidroid-provider", "header:x-pidroid-provider"]
    );

    // A placeholder in the tag is a misplaced placeholder: refused, nothing sent, audited at the
    // tag's normalized name whatever case it was sent in.
    let misuse = json!([["X-PiDroid-Provider", "pidroid-secret:provider-custom-p"]]);
    let m = refused(&f.fetch("POST", &url, misuse).await, "PlaceholderMisuse");
    assert!(m.contains("pidroid-secret:provider-custom-p"), "{m}");
    assert_eq!(server.requests().len(), 2);
    assert_eq!(
        f.refused_places(),
        [
            "header:x-pidroid-provider",
            "header:x-pidroid-provider",
            "header:x-pidroid-provider"
        ]
    );
}

/// `provider`'s route: [`custom_route`] `prefix` on [`CUSTOM_ORIGIN`].
fn route_of(provider: &str, prefix: &str) -> ModelRoute {
    ModelRoute {
        tool: false,
        provider: provider.into(),
        ..custom_route(prefix)
    }
}

/// The tag header naming `provider`.
fn tag(provider: &str) -> Value {
    json!(["x-pidroid-provider", provider])
}

/// Phase 2i (review I2): a tagged keyless request that is redirected on its own route sends no
/// tag on either hop, and files no refusal.
#[tokio::test]
async fn tag_not_sent_on_redirect_hop() {
    let server = ScriptedServer::start(vec![
        ("/p/a", vec![vec![Step::Redirect(307, "/p/b".into())]]),
        ("/p/b", ok(1)),
    ])
    .await;
    let f = fixture(Setup {
        providers: vec!["custom-p".into()],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![route_of("custom-p", "/p/")],
        ..Setup::default()
    })
    .await;
    let v = f
        .fetch(
            "POST",
            &format!("{CUSTOM_ORIGIN}/p/a"),
            json!([["X-PiDroid-Provider", "custom-p"]]),
        )
        .await;
    assert_eq!(passed(&v), 200);
    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| !has_tag(r)), "the tag was sent");
    assert!(f.refused_places().is_empty());
}

/// Phase 2i (A1, P3): a keyless hop is checked as the provider its tag names, whichever other
/// route on the origin also matches it.
#[tokio::test]
async fn keyless_hop_checked_as_its_tag() {
    let server = ScriptedServer::start(vec![("/v1/team/x", ok(2))]).await;
    let url = format!("{CUSTOM_ORIGIN}/v1/team/x");
    for (named, other) in [("custom-a", "custom-b"), ("custom-b", "custom-a")] {
        for (providers, passes) in [(named, true), (other, false)] {
            let f = fixture(Setup {
                providers: vec![providers.into()],
                rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
                routes: vec![
                    route_of("custom-a", "/v1/"),
                    route_of("custom-b", "/v1/team/"),
                ],
                ..Setup::default()
            })
            .await;
            let v = f.fetch("GET", &url, json!([tag(named)])).await;
            if passes {
                assert_eq!(passed(&v), 200, "{named} with {providers}");
            } else {
                let m = refused(&v, "CapabilityDenied");
                assert!(m.contains(&format!("call /model/{named}")), "{m}");
            }
        }
    }
    assert_eq!(server.requests().len(), 2);
}

/// Phase 2i (Q16): a keyless request on a route that names no provider is refused, never
/// attributed by its address; one to an origin no route has goes by `net:` as before.
#[tokio::test]
async fn keyless_untagged_refused() {
    let server = ScriptedServer::start(vec![("/v1/x", ok(1))]).await;
    let other = ScriptedServer::start(vec![("/x", ok(1))]).await;
    let f = fixture(Setup {
        providers: vec!["custom-a".into(), "custom-b".into()],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![
            route_of("custom-a", "/v1/"),
            route_of("custom-b", "/v1/team/"),
        ],
        net: vec![CUSTOM_ORIGIN.into(), other.origin()],
        ..Setup::default()
    })
    .await;
    let m = refused(
        &f.fetch("GET", &format!("{CUSTOM_ORIGIN}/v1/x"), json!([]))
            .await,
        "CapabilityDenied",
    );
    assert_eq!(
        m,
        "CapabilityDenied: https://custom.test: a model request names no provider"
    );
    assert!(server.requests().is_empty());
    assert_eq!(f.refused_places(), ["header:x-pidroid-provider"]);
    assert_eq!(f.requests(), 0);
    let v = f
        .fetch("GET", &format!("{}/x", other.origin()), json!([]))
        .await;
    assert_eq!(passed(&v), 200);
    assert_eq!(other.requests().len(), 1);
}

/// Phase 2i (Q1, Q2, F4): a tag that names an unconfigured provider, or a provider none of
/// whose routes this request is on, is refused before anything is sent (whatever `net:`
/// allows), and audited as a refused tag header.
#[tokio::test]
async fn tag_refusals() {
    let server = ScriptedServer::start(vec![("/other", ok(1))]).await;
    let other = ScriptedServer::start(vec![("/v1/x", ok(1))]).await;
    let f = fixture(Setup {
        providers: vec!["custom-a".into(), "custom-zz".into()],
        rewrites: vec![
            (CUSTOM_ORIGIN.into(), server.origin()),
            ("https://other.test".into(), other.origin()),
        ],
        routes: vec![route_of("custom-a", "/v1/")],
        net: vec![CUSTOM_ORIGIN.into(), "https://other.test".into()],
        ..Setup::default()
    })
    .await;
    let cases = [
        (
            "custom-zz",
            format!("{CUSTOM_ORIGIN}/v1/x"),
            "https://custom.test: provider custom-zz is not configured",
        ),
        (
            "custom-a",
            format!("{CUSTOM_ORIGIN}/other"),
            "https://custom.test: provider custom-a has no route for this request",
        ),
        (
            "custom-a",
            "https://other.test/v1/x".into(),
            "https://other.test: provider custom-a has no route for this request",
        ),
    ];
    for (n, (named, url, text)) in cases.iter().enumerate() {
        let m = refused(
            &f.fetch("GET", url, json!([tag(named)])).await,
            "CapabilityDenied",
        );
        assert_eq!(m, format!("CapabilityDenied: {text}"));
        assert_eq!(f.refused_places(), vec!["header:x-pidroid-provider"; n + 1]);
    }
    assert!(server.requests().is_empty());
    assert!(other.requests().is_empty());
}

/// Phase 2i (A1): a keyed hop is checked as its key's provider, not by the route its address
/// also matches.
#[tokio::test]
async fn keyed_hop_checked_as_its_provider() {
    let server = ScriptedServer::start(vec![("/v1/team/x", ok(1))]).await;
    let url = format!("{CUSTOM_ORIGIN}/v1/team/x");
    for (providers, passes) in [("custom-a", true), ("custom-b", false)] {
        let f = fixture(Setup {
            providers: vec![providers.into()],
            bindings: vec![key_binding("custom-a", CUSTOM_ORIGIN)],
            rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
            // `custom-b`'s route first: an address-chosen route would be its.
            routes: vec![
                route_of("custom-b", "/v1/team/"),
                route_of("custom-a", "/v1/"),
            ],
            ..Setup::default()
        })
        .await;
        let v = f.fetch("POST", &url, placeholder("custom-a")).await;
        if passes {
            assert_eq!(passed(&v), 200);
        } else {
            let m = refused(&v, "CapabilityDenied");
            assert!(m.contains("call /model/custom-a"), "{m}");
        }
    }
    assert_eq!(
        authorizations(&server),
        [Some("Bearer test-key".to_string())]
    );
}

/// Spec Review focus 1: a keyed hop takes its own provider's route, so it never connects to a
/// local address through another provider's "On my local network" route on the same origin.
#[tokio::test]
async fn keyed_hop_never_takes_local_flag() {
    let server = ScriptedServer::start(vec![("/v1/models", ok(1))]).await;
    let port = server.origin().rsplit(':').next().unwrap().to_string();
    let origin = format!("http://llm.lan:{port}");
    let p = ModelRoute {
        tool: false,
        provider: "custom-p".into(),
        origin: origin.clone(),
        path_prefix: None,
        methods: None,
        local_network: false,
    };
    let q = ModelRoute {
        tool: false,
        provider: "custom-q".into(),
        origin: origin.clone(),
        path_prefix: Some("/v1/".into()),
        methods: Some(vec!["GET".into(), "POST".into()]),
        local_network: true,
    };
    let f = fixture(Setup {
        providers: vec!["custom-p".into(), "custom-q".into()],
        bindings: vec![key_binding("custom-p", &origin)],
        routes: vec![p, q],
        ..Setup::default()
    })
    .await;
    f.egress
        .debug_set_dns("llm.lan", vec!["127.0.0.1".parse::<IpAddr>().unwrap()]);
    let url = format!("{origin}/v1/models");
    let m = refused(
        &f.fetch("GET", &url, placeholder("custom-p")).await,
        "SsrfBlocked",
    );
    assert!(m.contains("llm.lan -> 127.0.0.1"), "{m}");
    assert!(server.requests().is_empty());
    let v = f.fetch("GET", &url, json!([tag("custom-q")])).await;
    assert_eq!(passed(&v), 200);
    assert_eq!(authorizations(&server), [None]);
}

/// Phase 2i: a redirect hop keeps the request's provider; a hop off that provider's routes is
/// refused, even onto another provider's route on the same origin.
#[tokio::test]
async fn redirect_off_route_refused() {
    let server = ScriptedServer::start(vec![
        ("/p/a", vec![vec![Step::Redirect(307, "/q/b".into())]]),
        ("/q/b", ok(1)),
    ])
    .await;
    let f = fixture(Setup {
        providers: vec!["custom-p".into(), "custom-q".into()],
        bindings: vec![key_binding("custom-p", CUSTOM_ORIGIN)],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![route_of("custom-p", "/p/"), route_of("custom-q", "/q/")],
        ..Setup::default()
    })
    .await;
    let mut headers = placeholder("custom-p");
    headers.as_array_mut().unwrap().push(tag("custom-p"));
    let m = refused(
        &f.fetch("POST", &format!("{CUSTOM_ORIGIN}/p/a"), headers)
            .await,
        "CapabilityDenied",
    );
    assert_eq!(
        m,
        "CapabilityDenied: https://custom.test: provider custom-p has no route for this request"
    );
    assert_eq!(
        authorizations(&server),
        [Some("Bearer test-key".to_string())]
    );
    assert_eq!(f.refused_places(), ["header:x-pidroid-provider"]);
}

/// Phase 2i: a pinned hop is on no route, so a redirect into a local-network device that names
/// a provider is refused `has no route for this request` (audited, no card filed, nothing sent
/// there), even where that provider has a route on the device's origin.
#[tokio::test]
async fn pinned_hop_tag_refused() {
    let lan = ScriptedServer::start(vec![("/v1/x", ok(1))]).await;
    let lan_origin = format!(
        "http://lan.test:{}",
        lan.origin().rsplit(':').next().unwrap()
    );
    let server = ScriptedServer::start(vec![(
        "/v1/a",
        vec![vec![Step::Redirect(307, format!("{lan_origin}/v1/x"))]],
    )])
    .await;
    let on_lan = ModelRoute {
        tool: false,
        origin: lan_origin.clone(),
        local_network: true,
        ..custom_route("/v1/")
    };
    let f = fixture(Setup {
        providers: vec![CUSTOM.into()],
        rewrites: vec![(CUSTOM_ORIGIN.into(), server.origin())],
        routes: vec![custom_route("/v1/"), on_lan],
        ..Setup::default()
    })
    .await;
    f.egress
        .debug_set_dns("lan.test", vec!["127.0.0.1".parse::<IpAddr>().unwrap()]);
    // A live call, so the redirect hop into the device is pinned (a local-network hop).
    let call = f.lease_net_once("t1", CUSTOM_ORIGIN);
    let v = f
        .fetch_as(
            "GET",
            &format!("{CUSTOM_ORIGIN}/v1/a"),
            json!([tag(CUSTOM)]),
            Some(&call),
        )
        .await;
    let m = refused(&v, "CapabilityDenied");
    assert_eq!(
        m,
        format!("CapabilityDenied: {lan_origin}: provider custom-x has no route for this request")
    );
    assert_eq!(server.requests().len(), 1);
    assert!(lan.requests().is_empty());
    assert!(f.broker.pending().unwrap().is_empty(), "no card is filed");
    assert_eq!(f.refused_places(), ["header:x-pidroid-provider"]);
}

/// One built-in row of the shared-origin pair: its route, its key binding (value `value`) and the
/// header its key goes in (the first slot of its `api_key` method).
struct Shared {
    id: String,
    route: ModelRoute,
    binding: (SecretBinding, String),
    slot: AuthSlot,
}

impl Shared {
    fn new(row: &common::Row, value: &str) -> Shared {
        let b = builtin(&row.id).expect("the fixture row is a Rust row");
        let binding = builtin_binding(b).expect("a chat row has an api_key method");
        let slot = binding.auths[0].clone();
        Shared {
            id: row.id.clone(),
            route: builtin_route(b).expect("a built-in row has a route"),
            binding: (binding, value.into()),
            slot,
        }
    }

    /// The header carrying this row's key placeholder, in its first slot.
    fn key_header(&self) -> Value {
        json!([
            self.slot.header,
            format!(
                "{}pidroid-secret:{}",
                self.slot.prefix,
                secret_name(&self.id)
            )
        ])
    }
}

/// Phase 2i (spec Testing, Rust egress 1): two built-in rows on one origin keep their keys and
/// their `model:` decisions apart, on the real table's rows (`common::shared_rows`).
#[tokio::test]
async fn shared_builtin_origin_keys_apart() {
    let Some((rx, ry)) = shared_rows() else {
        return;
    };
    let (x, y) = (Shared::new(&rx, "key-x"), Shared::new(&ry, "key-y"));
    let origin = rx.origin.clone();
    let url = format!("{origin}/v1/chat");
    let setup = |providers: Vec<String>, server: &ScriptedServer| Setup {
        providers,
        bindings: vec![x.binding.clone(), y.binding.clone()],
        rewrites: vec![(origin.clone(), server.origin())],
        routes: vec![x.route.clone(), y.route.clone()],
        ..Setup::default()
    };
    let both = vec![x.id.clone(), y.id.clone()];

    // Each row's placeholder in its own slot: its value arrives, the other's never does.
    for (own, other) in [(&x, "key-y"), (&y, "key-x")] {
        let server = ScriptedServer::start(vec![("/v1/chat", ok(1))]).await;
        let f = fixture(setup(both.clone(), &server)).await;
        let v = f.fetch("POST", &url, json!([own.key_header()])).await;
        assert_eq!(passed(&v), 200, "{}", own.id);
        let reqs = server.requests();
        assert_eq!(reqs.len(), 1);
        let value = if own.id == x.id { "key-x" } else { "key-y" };
        let sent = reqs[0]
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&own.slot.header))
            .map(|(_, v)| v.clone());
        assert_eq!(
            sent,
            Some(format!("{}{value}", own.slot.prefix)),
            "{}",
            own.id
        );
        assert!(
            reqs[0].headers.iter().all(|(_, v)| !v.contains(other)),
            "{other} reached {}'s request",
            own.id
        );
    }

    // `providers: [X]` only: Y's keyed request is refused, X's passes.
    let server = ScriptedServer::start(vec![("/v1/chat", ok(1))]).await;
    let f = fixture(setup(vec![x.id.clone()], &server)).await;
    let m = refused(
        &f.fetch("POST", &url, json!([y.key_header()])).await,
        "CapabilityDenied",
    );
    assert!(m.contains(&format!("call /model/{}", y.id)), "{m}");
    assert!(server.requests().is_empty());
    assert_eq!(
        passed(&f.fetch("POST", &url, json!([x.key_header()])).await),
        200
    );
    assert_eq!(server.requests().len(), 1);

    // X's key with Y's tag: refused, nothing more sent.
    let m = refused(
        &f.fetch("POST", &url, json!([x.key_header(), tag(&y.id)]))
            .await,
        "CapabilityDenied",
    );
    assert!(
        m.contains(&format!(
            "provider {} does not match the key of {}",
            y.id, x.id
        )),
        "{m}"
    );
    assert_eq!(server.requests().len(), 1);

    // Both placeholders in one request: misuse, and the server sees nothing for it.
    let server = ScriptedServer::start(vec![("/v1/chat", ok(1))]).await;
    let f = fixture(setup(both, &server)).await;
    let m = refused(
        &f.fetch("POST", &url, json!([x.key_header(), y.key_header()]))
            .await,
        "PlaceholderMisuse",
    );
    assert!(m.contains("carries the keys of two providers"), "{m}");
    assert!(server.requests().is_empty());
}

/// An extension provider `id` with a key (`Bearer`) for `ORIGIN_EXT`, reaching only it.
fn ext_decl(id: &str, keyed: bool) -> ExtProviderDecl {
    ExtProviderDecl {
        tool_origins: vec![],
        id: id.into(),
        name: "Example".into(),
        key_hint: None,
        key: keyed.then(|| ExtKey {
            origins: vec![EXT_ORIGIN.into()],
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }),
        origins: vec![ExtOrigin {
            origin: EXT_ORIGIN.into(),
            path_prefix: None,
            methods: None,
            local_network: false,
        }],
    }
}

const EXT_ORIGIN: &str = "https://ext.test";
const OUTSIDE_ORIGIN: &str = "https://outside.test";

/// The registry of the extension providers `decls`, each enabled, with `stored` keys.
fn ext_registry(decls: &[ExtProviderDecl], stored: &[SecretBinding]) -> Registry {
    Registry::new(
        Vec::new(),
        decls
            .iter()
            .map(|d| ExtProvider {
                decl: d.clone(),
                ext: "example".into(),
                enabled: true,
            })
            .collect(),
        stored
            .iter()
            .map(|b| {
                (
                    b.clone(),
                    CredentialState {
                        kind: CredentialKind::ApiKey,
                        expired: false,
                    },
                )
            })
            .collect(),
    )
}

/// A hop to an origin outside an extension provider's declared origins is refused whether it
/// carries the provider's key or only its tag, whatever `net:` allows; the routes are the
/// registry's own.
#[tokio::test]
async fn ext_provider_hop_outside_routes_refused() {
    let server = ScriptedServer::start(vec![("/v1/x", ok(2))]).await;
    let keyed = ext_decl("ext-keyed", true);
    let keyless = ext_decl("ext-keyless", false);
    let binding = keyed.binding().unwrap();
    let reg = ext_registry(&[keyed, keyless], std::slice::from_ref(&binding));
    assert!(reg.has_usable_credential("ext-keyed"));
    let f = fixture(Setup {
        providers: reg.routed(),
        bindings: vec![(binding, KEY.into())],
        rewrites: vec![
            (EXT_ORIGIN.into(), server.origin()),
            (OUTSIDE_ORIGIN.into(), server.origin()),
        ],
        routes: reg.routes(),
        net: vec![OUTSIDE_ORIGIN.into()],
        ..Setup::default()
    })
    .await;
    // The keyed hop to an undeclared origin: the placeholder goes nowhere there.
    let m = refused(
        &f.fetch(
            "POST",
            &format!("{OUTSIDE_ORIGIN}/v1/x"),
            placeholder("ext-keyed"),
        )
        .await,
        "PlaceholderMisuse",
    );
    assert!(m.contains("pidroid-secret:provider-ext-keyed"), "{m}");
    // The tagged keyless hop to an undeclared origin: the provider has no route for it.
    let m = refused(
        &f.fetch(
            "GET",
            &format!("{OUTSIDE_ORIGIN}/v1/x"),
            json!([tag("ext-keyless")]),
        )
        .await,
        "CapabilityDenied",
    );
    assert!(m.contains("provider ext-keyless has no route"), "{m}");
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn tagged_keyless_hop_to_declared_origin_metered() {
    let server = ScriptedServer::start(vec![("/v1/x", ok(1))]).await;
    let keyless = ext_decl("ext-keyless", false);
    let reg = ext_registry(&[keyless], &[]);
    let f = fixture(Setup {
        providers: reg.routed(),
        rewrites: vec![(EXT_ORIGIN.into(), server.origin())],
        routes: reg.routes(),
        ..Setup::default()
    })
    .await;
    let v = f
        .fetch(
            "GET",
            &format!("{EXT_ORIGIN}/v1/x"),
            json!([tag("ext-keyless")]),
        )
        .await;
    assert_eq!(passed(&v), 200);
    assert_eq!(f.requests(), 1);
    assert!(f.broker.pending().unwrap().is_empty(), "no card is filed");
    assert_eq!(authorizations(&server), [None]);
}

/// Two extension providers on one origin each keep their own key and route.
#[tokio::test]
async fn shared_origin_between_providers_allowed() {
    let server = ScriptedServer::start(vec![("/v1/x", ok(2))]).await;
    let (a, b) = (ext_decl("ext-a", true), ext_decl("ext-b", true));
    let (ba, bb) = (a.binding().unwrap(), b.binding().unwrap());
    let reg = ext_registry(&[a, b], &[ba.clone(), bb.clone()]);
    let f = fixture(Setup {
        providers: reg.routed(),
        bindings: vec![(ba, KEY.into()), (bb, KEY.into())],
        rewrites: vec![(EXT_ORIGIN.into(), server.origin())],
        routes: reg.routes(),
        ..Setup::default()
    })
    .await;
    for id in ["ext-a", "ext-b"] {
        let v = f
            .fetch("POST", &format!("{EXT_ORIGIN}/v1/x"), placeholder(id))
            .await;
        assert_eq!(passed(&v), 200, "{id}");
    }
    assert_eq!(server.requests().len(), 2);
}

/// The stored secrets `read` as egress applies them for `reg`.
fn live(reg: &Registry, read: &[(SecretBinding, String)]) -> Vec<(SecretBinding, String)> {
    reg.live_bindings(read.to_vec())
}

/// An update that moves the key's origins leaves the old key stored but not applied: the
/// placeholder on a hop to the old key origin gets nothing injected and is refused.
#[tokio::test]
async fn rebound_ext_key_not_injected() {
    let server = ScriptedServer::start(vec![("/v1/x", ok(1))]).await;
    let old = ext_decl("ext-a", true);
    let mut new = old.clone();
    new.origins.push(ExtOrigin {
        origin: OUTSIDE_ORIGIN.into(),
        path_prefix: None,
        methods: None,
        local_network: false,
    });
    new.key.as_mut().unwrap().origins = vec![OUTSIDE_ORIGIN.into()];
    let stored = old.binding().unwrap();
    let reg = ext_registry(&[new], std::slice::from_ref(&stored));
    assert!(!reg.has_usable_credential("ext-a"));
    let f = fixture(Setup {
        providers: reg.routed(),
        bindings: live(&reg, &[(stored, KEY.into())]),
        rewrites: vec![(EXT_ORIGIN.into(), server.origin())],
        routes: reg.routes(),
        ..Setup::default()
    })
    .await;
    refused(
        &f.fetch("POST", &format!("{EXT_ORIGIN}/v1/x"), placeholder("ext-a"))
            .await,
        "PlaceholderMisuse",
    );
    assert!(server.requests().is_empty());
}

/// An update that drops the key leaves a stale one stored: tagged keyless hops still pass.
#[tokio::test]
async fn keyless_after_update_ignores_stale_key() {
    let server = ScriptedServer::start(vec![("/v1/x", ok(1))]).await;
    let stored = ext_decl("ext-a", true).binding().unwrap();
    let reg = ext_registry(&[ext_decl("ext-a", false)], &[]);
    let f = fixture(Setup {
        providers: reg.routed(),
        bindings: live(&reg, &[(stored, KEY.into())]),
        rewrites: vec![(EXT_ORIGIN.into(), server.origin())],
        routes: reg.routes(),
        ..Setup::default()
    })
    .await;
    let v = f
        .fetch("GET", &format!("{EXT_ORIGIN}/v1/x"), json!([tag("ext-a")]))
        .await;
    assert_eq!(passed(&v), 200);
    assert_eq!(authorizations(&server), [None]);
}

/// With its key saved, a keyed extension provider's requests to its key origin carry the key
/// placeholder (a tag alone is refused there, as for every keyed provider), while a tagged
/// keyless request to a declared origin the key never goes to passes without a key.
#[tokio::test]
async fn keyed_ext_provider_tag_alone_only_off_key_origins() {
    let server = ScriptedServer::start(vec![("/v1/x", ok(3))]).await;
    let mut decl = ext_decl("ext-a", true);
    decl.origins.push(ExtOrigin {
        origin: OUTSIDE_ORIGIN.into(),
        path_prefix: None,
        methods: None,
        local_network: false,
    });
    let binding = decl.binding().unwrap();
    let reg = ext_registry(&[decl], std::slice::from_ref(&binding));
    let f = fixture(Setup {
        providers: reg.routed(),
        bindings: live(&reg, &[(binding, KEY.into())]),
        rewrites: vec![
            (EXT_ORIGIN.into(), server.origin()),
            (OUTSIDE_ORIGIN.into(), server.origin()),
        ],
        routes: reg.routes(),
        ..Setup::default()
    })
    .await;
    let m = refused(
        &f.fetch("GET", &format!("{EXT_ORIGIN}/v1/x"), json!([tag("ext-a")]))
            .await,
        "CapabilityDenied",
    );
    assert!(
        m.contains("provider ext-a is named without its saved key"),
        "{m}"
    );
    let keyed = json!([
        tag("ext-a"),
        ["authorization", "Bearer pidroid-secret:provider-ext-a"]
    ]);
    let v = f.fetch("GET", &format!("{EXT_ORIGIN}/v1/x"), keyed).await;
    assert_eq!(passed(&v), 200);
    let v = f
        .fetch(
            "GET",
            &format!("{OUTSIDE_ORIGIN}/v1/x"),
            json!([tag("ext-a")]),
        )
        .await;
    assert_eq!(passed(&v), 200);
    assert_eq!(
        authorizations(&server),
        [Some(format!("Bearer {KEY}")), None]
    );
}

const TOOL_ORIGIN: &str = "https://tool.test";

/// A keyed extension provider that also declares `TOOL_ORIGIN` as a tool origin its key may go to.
fn tool_decl(id: &str) -> ExtProviderDecl {
    let mut d = ext_decl(id, true);
    d.tool_origins = vec![TOOL_ORIGIN.into()];
    d.key.as_mut().unwrap().origins.push(TOOL_ORIGIN.into());
    d
}

/// A hop to a tool origin carries the provider's key and goes by `net:` (a card without a
/// grant), is not metered by the model budget, and a tagged hop with no key is refused.
#[tokio::test]
async fn tool_origin_hop_is_net_and_unmetered() {
    let server = ScriptedServer::start(vec![("/mcp", ok(2))]).await;
    let d = tool_decl("ext-tool");
    let binding = d.binding().unwrap();
    let reg = ext_registry(&[d], std::slice::from_ref(&binding));
    assert_eq!(reg.routed(), ["ext-tool"]);
    let f = fixture(Setup {
        providers: reg.routed(),
        bindings: vec![(binding, KEY.into())],
        rewrites: vec![(TOOL_ORIGIN.into(), server.origin())],
        routes: reg.routes(),
        net: vec![TOOL_ORIGIN.into()],
        ..Setup::default()
    })
    .await;
    let v = f
        .fetch(
            "POST",
            &format!("{TOOL_ORIGIN}/mcp"),
            placeholder("ext-tool"),
        )
        .await;
    assert_eq!(passed(&v), 200, "{v}");
    assert_eq!(f.requests(), 0, "a tool origin is not metered");
    assert_eq!(authorizations(&server), [Some(format!("Bearer {KEY}"))]);
    // Named by its tag alone, with the key stored: refused as on a model route.
    let m = refused(
        &f.fetch(
            "POST",
            &format!("{TOOL_ORIGIN}/mcp"),
            json!([tag("ext-tool")]),
        )
        .await,
        "CapabilityDenied",
    );
    assert!(m.contains("named without its saved key"), "{m}");
}
