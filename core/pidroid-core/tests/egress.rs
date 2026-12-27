//! Grant-checked `fetch` with header-only secret binding (Task 6), egress hardening
//! (Phase 1a Task 5: SSRF filter, header timeout, abort before headers) and broker grants
//! (Phase 1a Task 12b).

use crate::common;
use crate::common::gate::Gate;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    gate, gate::eventually, grant, granted_broker, key_header, keyed_row, net, origin_specs, spec,
    test_config,
};
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{
    ApprovalAnswer, Broker, GateVerdict, GrantScope, PendingApproval, Request,
};
use pidroid_core::egress::routes::{EgressRoutes, ModelRoute};
use pidroid_core::egress::{AuthSlot, Egress, EgressConfig, EgressSecrets, SecretBinding};
use pidroid_core::policy::{AuditKind, RecordingSink};
use pidroid_core::providers::{builtin, secret_name};
use pidroid_core::runtime::{HostFn, RuntimeHandle, RuntimeLimits};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const SECRET: &str = "test-key";
const PLACEHOLDER: &str = "pidroid-secret:anthropic";
const ANTHROPIC: &str = "https://api.anthropic.com";

/// The secret `anthropic` (a plain secret, no provider's key) in `header` after `prefix`.
fn binding(origins: &[&str], header: &str, prefix: &str) -> (SecretBinding, String) {
    (
        SecretBinding {
            name: "anthropic".into(),
            origins: origins.iter().map(|s| s.to_string()).collect(),
            auths: vec![AuthSlot {
                user: None,
                header: header.into(),
                prefix: prefix.into(),
            }],
            method: "api_key".into(),
        },
        SECRET.into(),
    )
}

/// [`binding`] as the provider `anthropic`'s key (`provider-anthropic`, the provider of
/// [`model_route`]), in `x-api-key`.
fn provider_binding(origins: &[&str]) -> (SecretBinding, String) {
    let mut b = binding(origins, "x-api-key", "");
    b.0.name = secret_name("anthropic");
    b
}

/// The model route of these tests: `anthropic` on its origin, any path and method.
fn model_route() -> EgressRoutes {
    EgressRoutes::new(vec![ModelRoute {
        tool: false,
        provider: "anthropic".into(),
        origin: ANTHROPIC.into(),
        path_prefix: None,
        methods: None,
        local_network: false,
    }])
}

fn config(allowed: &[&str]) -> EgressConfig {
    audited(allowed, Arc::new(RecordingSink::default()))
}

fn audited(allowed: &[&str], audit: Arc<RecordingSink>) -> EgressConfig {
    EgressConfig::new(audit, granted_broker(allowed))
}

/// Host functions over `broker`.
fn host_broker(
    broker: Arc<Broker>,
    bindings: Vec<(SecretBinding, String)>,
    rewrites: Vec<(String, String)>,
) -> HashMap<String, HostFn> {
    Arc::new(Egress::new(EgressConfig {
        secrets: EgressSecrets::new(bindings),
        model_routes: model_route(),
        origin_rewrites: rewrites,
        ..EgressConfig::new(Arc::new(RecordingSink::default()), broker)
    }))
    .host_fns()
}

fn host(
    allowed: &[&str],
    bindings: Vec<(SecretBinding, String)>,
    rewrites: Vec<(String, String)>,
) -> HashMap<String, HostFn> {
    Arc::new(Egress::new(EgressConfig {
        secrets: EgressSecrets::new(bindings),
        model_routes: model_route(),
        origin_rewrites: rewrites,
        ..config(allowed)
    }))
    .host_fns()
}

/// Host functions with `dns_overrides`.
fn host_dns(allowed: &[&str], dns: &[(&str, &str)]) -> HashMap<String, HostFn> {
    Arc::new(Egress::new(EgressConfig {
        dns_overrides: dns
            .iter()
            .map(|(h, ip)| (h.to_string(), ip.parse::<IpAddr>().unwrap()))
            .collect(),
        ..config(allowed)
    }))
    .host_fns()
}

/// Runs `body` as an async function body with `origin` bound as a JS constant, returning
/// its JSON result.
async fn run(host: HashMap<String, HostFn>, origin: &str, body: &str) -> Value {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
    let src = format!(
        "const origin = {}; export async function f(){{ {body} }}",
        serde_json::to_string(origin).unwrap()
    );
    rt.load_module("t", src).await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(10), rt.call("t", "f", "[]".into()))
        .await
        .expect("call did not finish within 10 s")
        .unwrap();
    serde_json::from_str(&out.json).unwrap()
}

/// JS that runs `call` and returns `{name, message}` of what it throws (or `{ok: true}`).
fn catching(call: &str) -> String {
    format!(
        "try {{ {call}; return {{ ok: true }}; }} catch (e) {{ return {{ name: e.name, message: String(e.message) }}; }}"
    )
}

fn assert_refused(v: &Value, code: &str) {
    let msg = v["message"]
        .as_str()
        .unwrap_or_else(|| panic!("not refused: {v}"));
    assert!(msg.starts_with(&format!("{code}:")), "{v}");
    assert!(!msg.contains(SECRET), "secret leaked into error: {msg}");
}

/// Mints and opens a lease on tool call `task` for reading every page of `origin` (ruling O9):
/// the gate asks for its first page, the user answers "Allow this site" once, and the gate run
/// again lets the call run. Returns the call's lease token as a JS string literal.
fn lease_net(broker: &Broker, task: &str, origin: &str) -> String {
    let req = [Request::net("GET", &format!("{origin}/")).unwrap()];
    let GateVerdict::Ask { approval_id } =
        broker.gate(task, None, None, "fetch", &req, None).unwrap()
    else {
        panic!("expected Ask");
    };
    broker
        .answer(&approval_id, ApprovalAnswer::AllowSite(GrantScope::Once))
        .unwrap();
    match broker.gate(task, None, None, "fetch", &req, None).unwrap() {
        GateVerdict::Allow { lease } => json!(lease).to_string(),
        v => panic!("expected Allow, got {v:?}"),
    }
}

/// JS `open(path, call, headers)`: one raw `fetch_open` of `origin + path` (GET, naming tool
/// call `call` when given) and its whole body, as `{url, text}`. A refusal throws.
const RAW_OPEN: &str = r#"async function open(path, call, headers = []) {
    const arg = { method: "GET", url: origin + path, headers, body: null };
    if (call !== undefined) arg.call = call;
    const [json] = await __host.fetch_open(JSON.stringify(arg), []);
    const res = JSON.parse(json);
    let text = "";
    for (;;) {
      const [j, bufs] = await __host.fetch_read(JSON.stringify({ id: res.id }), []);
      if (JSON.parse(j).done) break;
      text += String.fromCharCode(...new Uint8Array(bufs[0]));
    }
    return { url: res.url, text };
  }
  async function refusal(p) {
    try { await p; return "ok"; } catch (e) { return String(e.message); }
  }"#;

fn ok_route(path: &'static str) -> (&'static str, Vec<Vec<Step>>) {
    (path, vec![vec![Step::Chunk(b"ok".to_vec()), Step::End]])
}

#[tokio::test]
async fn json_ok() {
    let server = ScriptedServer::start(vec![(
        "/j",
        vec![vec![
            Step::Header("content-type", "application/json".into()),
            Step::Chunk(br#"{"ok":true}"#.to_vec()),
            Step::End,
        ]],
    )])
    .await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        r#"const res = await fetch(origin + "/j");
           return { status: res.status, ok: res.ok, ct: res.headers.get("Content-Type"), body: await res.json() };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"status": 200, "ok": true, "ct": "application/json", "body": {"ok": true}})
    );
}

#[tokio::test]
async fn chunks_intact() {
    let tail: Vec<u8> = (0u8..=255).collect();
    let server = ScriptedServer::start(vec![(
        "/c",
        vec![vec![
            Step::Chunk(vec![0xF0, 0x9F]),
            Step::Chunk(vec![0x99, 0x82]),
            Step::Chunk(tail.clone()),
            Step::End,
        ]],
    )])
    .await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        r#"const res = await fetch(origin + "/c");
           const reader = res.body.getReader();
           const parts = [];
           for (;;) {
             const { done, value } = await reader.read();
             if (done) break;
             if (!(value instanceof Uint8Array)) throw new Error("chunk is not a Uint8Array");
             parts.push(value);
           }
           const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
           let off = 0;
           for (const p of parts) { all.set(p, off); off += p.length; }
           return { bytes: Array.from(all), text: new TextDecoder().decode(all.subarray(0, 4)) };"#,
    )
    .await;
    let mut expected = vec![0xF0, 0x9F, 0x99, 0x82];
    expected.extend(tail);
    assert_eq!(v["bytes"], json!(expected));
    assert_eq!(v["text"], json!("🙂"));
}

/// A 5 MiB request body reaches the server byte for byte, and a 5 MiB response body reads back
/// byte for byte: bodies cross as attached buffers (R5, ruling O5).
#[tokio::test]
async fn large_body_roundtrip() {
    const SIZE: usize = 5 << 20;
    let pattern = |i: usize| (i * 7 % 251) as u8;
    let reply: Vec<u8> = (0..SIZE).map(pattern).collect();
    let server =
        ScriptedServer::start(vec![("/big", vec![vec![Step::Chunk(reply), Step::End]])]).await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        &format!(
            r#"const body = new Uint8Array({SIZE});
               for (let i = 0; i < body.length; i++) body[i] = (i * 7) % 251;
               const res = await fetch(origin + "/big", {{ method: "POST", body }});
               const got = new Uint8Array(await res.arrayBuffer());
               let bad = -1;
               for (let i = 0; i < got.length; i++) if (got[i] !== (i * 7) % 251) {{ bad = i; break; }}
               return {{ len: got.length, bad }};"#
        ),
    )
    .await;
    assert_eq!(v, json!({"len": SIZE, "bad": -1}));
    let sent = &server.requests()[0].body;
    assert_eq!(sent.len(), SIZE);
    assert!(sent.iter().enumerate().all(|(i, b)| *b == pattern(i)));
}

#[tokio::test]
async fn body_async_iteration() {
    let server = ScriptedServer::start(vec![(
        "/i",
        vec![vec![
            Step::Chunk(b"ab".to_vec()),
            Step::Chunk(b"cd".to_vec()),
            Step::End,
        ]],
    )])
    .await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        r#"const res = await fetch(origin + "/i");
           const dec = new TextDecoder();
           let s = "";
           for await (const chunk of res.body) s += dec.decode(chunk, { stream: true });
           return s;"#,
    )
    .await;
    assert_eq!(v, json!("abcd"));
}

#[tokio::test]
async fn header_substituted() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![vec![
            // An echo of the secret reaches JS unchanged (owner decision 2026-11-26).
            Step::Header("x-echo", SECRET.into()),
            Step::Chunk(b"ok".to_vec()),
            Step::End,
        ]],
    )])
    .await;
    let o = server.origin();
    // An origin no model route has: a plain secret, sent by `net:` (Phase 2i, Q16).
    let plain = "https://api.plain.test";
    let v = run(
        host(
            &[plain],
            vec![binding(&[plain], "x-api-key", "")],
            vec![(plain.into(), o.clone())],
        ),
        &o,
        r#"const res = await fetch("https://api.plain.test/v1/messages", {
             method: "POST",
             headers: { "X-Api-Key": "pidroid-secret:anthropic", "content-type": "application/json" },
             body: "{}",
           });
           return { url: res.url, headers: [...res.headers], text: await res.text() };"#,
    )
    .await;
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    let key: Vec<_> = reqs[0]
        .headers
        .iter()
        .filter(|(k, _)| k == "x-api-key")
        .collect();
    assert_eq!(key, vec![&("x-api-key".to_string(), SECRET.to_string())]);
    assert_eq!(reqs[0].body, b"{}");
    assert_eq!(v["url"], json!("https://api.plain.test/v1/messages"));
    assert_eq!(v["text"], json!("ok"));
}

#[tokio::test]
async fn prefix_applied() {
    let server = ScriptedServer::start(vec![ok_route("/p")]).await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![binding(&[&o], "authorization", "Bearer ")], vec![]),
        &o,
        r#"const res = await fetch(origin + "/p", { headers: [["Authorization", "Bearer pidroid-secret:anthropic"]] });
           return await res.text();"#,
    )
    .await;
    assert_eq!(v, json!("ok"));
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert!(
        reqs[0]
            .headers
            .contains(&("authorization".into(), format!("Bearer {SECRET}"))),
        "{:?}",
        reqs[0].headers
    );
}

#[tokio::test]
async fn placeholder_in_body_refused() {
    let server = ScriptedServer::start(vec![ok_route("/b")]).await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![binding(&[&o], "x-api-key", "")], vec![]),
        &o,
        &catching(
            r#"await fetch(origin + "/b", { method: "POST", headers: { "x-api-key": "pidroid-secret:anthropic" }, body: JSON.stringify({ k: "pidroid-secret:anthropic" }) })"#,
        ),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn placeholder_in_url_refused() {
    let server = ScriptedServer::start(vec![ok_route("/u")]).await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![binding(&[&o], "x-api-key", "")], vec![]),
        &o,
        &catching(r#"await fetch(origin + "/u?key=pidroid-secret:anthropic")"#),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn placeholder_to_unbound_origin_refused() {
    let server = ScriptedServer::start(vec![ok_route("/x")]).await;
    let o = server.origin();
    let v = run(
        host(
            &[&o, ANTHROPIC],
            vec![binding(&[ANTHROPIC], "x-api-key", "")],
            vec![],
        ),
        &o,
        &catching(
            r#"await fetch(origin + "/x", { headers: { "X-API-KEY": "pidroid-secret:anthropic" } })"#,
        ),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
    assert!(
        v["message"].as_str().unwrap().contains(PLACEHOLDER),
        "error should name the placeholder: {v}"
    );
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn placeholder_in_other_header_refused() {
    let server = ScriptedServer::start(vec![ok_route("/h")]).await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![binding(&[&o], "x-api-key", "")], vec![]),
        &o,
        &catching(
            r#"await fetch(origin + "/h", { headers: { "x-other": "pidroid-secret:anthropic" } })"#,
        ),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn redirect_strips_secret() {
    let second = ScriptedServer::start(vec![ok_route("/land")]).await;
    let b = second.origin();
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![Step::Redirect(302, format!("{b}/land"))]],
    )])
    .await;
    let a = first.origin();
    let v = run(
        host(&[&a, &b], vec![binding(&[&a], "x-api-key", "")], vec![]),
        &a,
        r#"const res = await fetch(origin + "/start", { headers: { "x-api-key": "pidroid-secret:anthropic" } });
           return { url: res.url, redirected: res.redirected, text: await res.text() };"#,
    )
    .await;
    assert_eq!(v["url"], json!(format!("{b}/land")));
    assert_eq!(v["redirected"], json!(true));
    assert_eq!(v["text"], json!("ok"));
    let at_a = first.requests();
    assert_eq!(at_a.len(), 1);
    assert!(at_a[0]
        .headers
        .contains(&("x-api-key".into(), SECRET.into())));
    let at_b = second.requests();
    assert_eq!(at_b.len(), 1);
    assert!(
        !at_b[0].headers.iter().any(|(k, _)| k == "x-api-key"),
        "secret header followed the redirect: {:?}",
        at_b[0].headers
    );
    assert!(!at_b[0].headers.iter().any(|(_, v)| v.contains(SECRET)));
}

#[tokio::test]
async fn redirect_to_disallowed_origin_refused() {
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![Step::Redirect(302, "http://127.0.0.1:1/nope".into())]],
    )])
    .await;
    let a = first.origin();
    let v = run(
        host(&[&a], vec![], vec![]),
        &a,
        &catching(r#"await fetch(origin + "/start")"#),
    )
    .await;
    assert_refused(&v, "CapabilityRequired");
    assert!(
        v["message"]
            .as_str()
            .unwrap()
            .starts_with("CapabilityRequired: read /net/http:1/127.0.0.1/nope "),
        "{v}"
    );
}

#[tokio::test]
async fn redirect_methods() {
    let server = ScriptedServer::start(vec![
        (
            "/see-other",
            vec![vec![Step::Redirect(303, "/land".into())]],
        ),
        ("/found", vec![vec![Step::Redirect(302, "/land".into())]]),
        ("/temp", vec![vec![Step::Redirect(307, "/land".into())]]),
        ok_route("/land"),
    ])
    .await;
    let o = server.origin();
    run(
        host(&[&o], vec![], vec![]),
        &o,
        r#"for (const p of ["/see-other", "/found", "/temp"]) {
             const res = await fetch(origin + p, { method: "POST", body: "data" });
             await res.text();
           }
           return null;"#,
    )
    .await;
    let landed: Vec<(String, Vec<u8>)> = server
        .requests()
        .into_iter()
        .filter(|r| r.path == "/land")
        .map(|r| (r.method, r.body))
        .collect();
    assert_eq!(
        landed,
        vec![
            ("GET".to_string(), vec![]),
            ("GET".to_string(), vec![]),
            ("POST".to_string(), b"data".to_vec()),
        ]
    );
}

#[tokio::test]
async fn origin_not_allowed() {
    let server = ScriptedServer::start(vec![ok_route("/o")]).await;
    let o = server.origin();
    let v = run(
        host(&["https://example.com"], vec![], vec![]),
        &o,
        &catching(r#"await fetch(origin + "/o")"#),
    )
    .await;
    assert_refused(&v, "CapabilityRequired");
    assert!(server.requests().is_empty());
    // Only non-http schemes keep `OriginNotAllowed`.
    let v = run(
        host(&["https://example.com"], vec![], vec![]),
        &o,
        &catching(r#"await fetch("ftp://example.com/x")"#),
    )
    .await;
    assert_refused(&v, "OriginNotAllowed");
}

#[tokio::test]
async fn abort_cancels() {
    let server = ScriptedServer::start(vec![(
        "/slow",
        vec![vec![
            Step::Chunk(b"first".to_vec()),
            Step::Sleep(Duration::from_secs(30)),
            Step::Chunk(b"never".to_vec()),
            Step::End,
        ]],
    )])
    .await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        r#"const ac = new AbortController();
           const res = await fetch(origin + "/slow", { signal: ac.signal });
           const reader = res.body.getReader();
           const first = await reader.read();
           setTimeout(() => ac.abort(), 50);
           try {
             await reader.read();
             return { name: "none" };
           } catch (e) {
             return { name: e.name, first: new TextDecoder().decode(first.value) };
           }"#,
    )
    .await;
    assert_eq!(v, json!({"name": "AbortError", "first": "first"}));
}

#[tokio::test]
async fn aborted_signal_rejects_before_sending() {
    let server = ScriptedServer::start(vec![ok_route("/a")]).await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        &catching(r#"await fetch(origin + "/a", { signal: AbortSignal.abort() })"#),
    )
    .await;
    assert_eq!(v["name"], json!("AbortError"));
    assert!(server.requests().is_empty());
}

// ---- Phase 1a Task 5: egress hardening ----

/// The port of a `http://127.0.0.1:<port>` origin.
fn port(origin: &str) -> u16 {
    origin.rsplit(':').next().unwrap().parse().unwrap()
}

#[tokio::test]
async fn ssrf_hostname_to_loopback_blocked() {
    let server = ScriptedServer::start(vec![ok_route("/r")]).await;
    let p = port(&server.origin());
    let o = format!("http://rebind.test:{p}");
    let v = run(
        host_dns(&[&o], &[("rebind.test", "127.0.0.1")]),
        &o,
        &catching(r#"await fetch(origin + "/r")"#),
    )
    .await;
    assert_refused(&v, "SsrfBlocked");
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn ssrf_localhost_loopback_only() {
    let server = ScriptedServer::start(vec![ok_route("/l")]).await;
    let p = port(&server.origin());
    let o = format!("http://localhost:{p}");
    let v = run(
        host_dns(&[&o], &[]),
        &o,
        r#"const res = await fetch(origin + "/l"); return await res.text();"#,
    )
    .await;
    assert_eq!(v, json!("ok"));
    let v = run(
        host_dns(&[&o], &[("localhost", "10.0.0.1")]),
        &o,
        &catching(r#"await fetch(origin + "/l")"#),
    )
    .await;
    assert_refused(&v, "SsrfBlocked");
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn ssrf_ip_literal_allowed() {
    let server = ScriptedServer::start(vec![ok_route("/i")]).await;
    let o = server.origin();
    assert!(o.starts_with("http://127.0.0.1:"), "{o}");
    let v = run(
        host_dns(&[&o], &[]),
        &o,
        r#"const res = await fetch(origin + "/i"); return await res.text();"#,
    )
    .await;
    assert_eq!(v, json!("ok"));
}

#[tokio::test]
async fn ssrf_unallowed_literal_blocked() {
    let second = ScriptedServer::start(vec![ok_route("/")]).await;
    let p2 = port(&second.origin());
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![Step::Redirect(302, format!("http://127.0.0.2:{p2}/"))]],
    )])
    .await;
    let a = first.origin();
    let allowed_name = format!("http://rebind.test:{p2}");
    let v = run(
        host_dns(&[&a, &allowed_name], &[]),
        &a,
        &catching(r#"await fetch(origin + "/start")"#),
    )
    .await;
    // The literal hop has no grant of its own: refused before any connect.
    assert_refused(&v, "CapabilityRequired");
    assert!(second.requests().is_empty());
}

#[tokio::test]
async fn ssrf_redirect_to_private_blocked() {
    let second = ScriptedServer::start(vec![ok_route("/")]).await;
    let p2 = port(&second.origin());
    let b = format!("http://rebind.test:{p2}");
    let first =
        ScriptedServer::start(vec![("/start", vec![vec![Step::Redirect(302, b.clone())]])]).await;
    let a = first.origin();
    let v = run(
        host_dns(&[&a, &b], &[("rebind.test", "127.0.0.1")]),
        &a,
        &catching(r#"await fetch(origin + "/start")"#),
    )
    .await;
    assert_refused(&v, "SsrfBlocked");
    assert_eq!(first.requests().len(), 1);
    assert!(second.requests().is_empty());
}

/// A server that accepts one connection, releases `accepted`, never answers, and reports how long
/// after the accept the client closed it (`None` if it stayed open for `stall`).
async fn stalled_server(
    stall: Duration,
    accepted: Gate,
) -> (String, tokio::sync::oneshot::Receiver<Option<Duration>>) {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        accepted.release();
        let accepted = Instant::now();
        let mut buf = [0u8; 4096];
        let closed = tokio::time::timeout(stall, async {
            while stream.read(&mut buf).await.map(|n| n > 0).unwrap_or(false) {}
        })
        .await
        .ok()
        .map(|()| accepted.elapsed());
        let _ = tx.send(closed);
    });
    (origin, rx)
}

#[tokio::test]
async fn abort_before_headers_cancels() {
    let accepted = Gate::closed();
    let (o, closed) = stalled_server(Duration::from_secs(20), accepted.clone()).await;
    // Keep the egress alive after the call returns, so only a cancel closes the connection.
    let egress = Arc::new(Egress::new(config(&[&o])));
    let mut host = egress.clone().host_fns();
    host.insert("accepted".into(), accepted.host_fn());
    // The abort waits for the server to have the connection: an abort that beats the connect
    // leaves the server waiting in `accept` for one that never comes.
    let v = run(
        host,
        &o,
        r#"const ac = new AbortController();
           let aborted = 0;
           __host.accepted("null").then(() => { aborted = Date.now(); ac.abort(); });
           try {
             await fetch(origin + "/slow", { signal: ac.signal });
             return { name: "none" };
           } catch (e) {
             return { name: e.name, ms: Date.now() - aborted };
           }"#,
    )
    .await;
    assert_eq!(v["name"], json!("AbortError"), "{v}");
    assert!(v["ms"].as_u64().unwrap() < 500, "{v}");
    let closed = closed.await.unwrap();
    assert!(
        closed.is_some_and(|d| d < Duration::from_secs(5)),
        "server saw the connection open for {closed:?}"
    );
    drop(egress);
}

#[tokio::test]
async fn header_timeout() {
    let (o, _closed) = stalled_server(Duration::from_secs(20), Gate::closed()).await;
    let v = run(
        Arc::new(Egress::new(EgressConfig {
            header_timeout: Duration::from_millis(200),
            ..config(&[&o])
        }))
        .host_fns(),
        &o,
        r#"const t0 = Date.now();
           try {
             await fetch(origin + "/slow");
             return { ok: true };
           } catch (e) {
             return { message: String(e.message), ms: Date.now() - t0 };
           }"#,
    )
    .await;
    assert_refused(&v, "Network");
    assert!(v["message"].as_str().unwrap().contains("timed out"), "{v}");
    // 200 ms timeout; a generous bound well below the 20 s stall.
    assert!(v["ms"].as_u64().unwrap() < 3000, "{v}");
}

#[tokio::test]
async fn placeholder_in_location_refused() {
    let second = ScriptedServer::start(vec![ok_route("/x")]).await;
    let p2 = port(&second.origin());
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![Step::Redirect(
            302,
            format!("http://127.0.0.1:{p2}/x?k=pidroid-secret:anthropic"),
        )]],
    )])
    .await;
    let a = first.origin();
    // The target is not even allowed: the Location is refused before the next hop is built.
    let v = run(
        host(&[&a], vec![binding(&[&a], "x-api-key", "")], vec![]),
        &a,
        &catching(
            r#"await fetch(origin + "/start", { headers: { "x-api-key": "pidroid-secret:anthropic" } })"#,
        ),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
    assert!(second.requests().is_empty());
}

#[tokio::test]
async fn response_passes_through_unscrubbed() {
    // Owner decision 2026-11-26: responses reach JS as received, even when they echo the key.
    let second = ScriptedServer::start(vec![ok_route("/land")]).await;
    let b = second.origin();
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![
            Step::Header("x-echo", SECRET.into()),
            Step::Redirect(302, format!("{b}/land?k={SECRET}")),
        ]],
    )])
    .await;
    let a = first.origin();
    let o2 = ScriptedServer::start(vec![(
        "/h",
        vec![vec![
            Step::Header("x-echo", SECRET.into()),
            Step::Header(SECRET, "1".into()),
            Step::Chunk(b"ok".to_vec()),
            Step::End,
        ]],
    )])
    .await;
    let c = o2.origin();
    let v = run(
        host(
            &[&a, &b, &c],
            vec![binding(&[&a, &c], "x-api-key", "")],
            vec![],
        ),
        &a,
        &format!(
            r#"const hdr = {{ "x-api-key": "pidroid-secret:anthropic" }};
           const r = await fetch(origin + "/start", {{ headers: hdr }});
           const h = await fetch("{c}/h", {{ headers: hdr }});
           return {{ url: r.url, headers: [...h.headers] }};"#
        ),
    )
    .await;
    assert_eq!(v["url"], json!(format!("{b}/land?k={SECRET}")), "{v}");
    let hs = v["headers"].as_array().unwrap();
    assert!(hs.iter().any(|h| h == &json!(["x-echo", SECRET])), "{v}");
    assert!(hs.iter().any(|h| h[0] == json!(SECRET)), "{v}");
    assert!(!v.to_string().contains("[redacted]"), "{v}");
}

// ---- Phase 1a Task 6: egress audit ----

#[tokio::test]
async fn egress_audited() {
    let server = ScriptedServer::start(vec![ok_route("/a")]).await;
    let o = server.origin();
    let audit = Arc::new(RecordingSink::default());
    let v = run(
        Arc::new(Egress::new(audited(&[&o], audit.clone()))).host_fns(),
        &o,
        r#"const res = await fetch(origin + "/a", { method: "POST", body: "hello" });
           return await res.text();"#,
    )
    .await;
    assert_eq!(v, json!("ok"));
    let events = audit.events.lock().unwrap().clone();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        events[0].kind,
        AuditKind::Egress {
            method: "POST".into(),
            origin: o.clone(),
            status: Some(200),
            bytes_out: 5,
        }
    );
}

#[tokio::test]
async fn refusal_audited() {
    let server = ScriptedServer::start(vec![ok_route("/b")]).await;
    let o = server.origin();
    let audit = Arc::new(RecordingSink::default());
    let v = run(
        Arc::new(Egress::new(EgressConfig {
            secrets: EgressSecrets::new(vec![binding(&[&o], "x-api-key", "")]),
            ..audited(&[&o], audit.clone())
        }))
        .host_fns(),
        &o,
        &catching(
            r#"await fetch(origin + "/b", { method: "POST", headers: { "x-api-key": "pidroid-secret:anthropic" }, body: JSON.stringify({ k: "pidroid-secret:anthropic" }) })"#,
        ),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
    let events = audit.events.lock().unwrap().clone();
    assert_eq!(
        events.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(),
        vec![AuditKind::PlaceholderRefused {
            origin: o.clone(),
            place: "body".into(),
        }]
    );
}

#[tokio::test]
async fn ssrf_block_audited() {
    let server = ScriptedServer::start(vec![ok_route("/r")]).await;
    let p = port(&server.origin());
    let o = format!("http://rebind.test:{p}");
    let audit = Arc::new(RecordingSink::default());
    let v = run(
        Arc::new(Egress::new(EgressConfig {
            dns_overrides: vec![("rebind.test".into(), "127.0.0.1".parse().unwrap())],
            ..audited(&[&o], audit.clone())
        }))
        .host_fns(),
        &o,
        &catching(r#"await fetch(origin + "/r")"#),
    )
    .await;
    assert_refused(&v, "SsrfBlocked");
    let events = audit.events.lock().unwrap().clone();
    assert_eq!(
        events.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(),
        vec![AuditKind::SsrfBlocked {
            host: "rebind.test".into(),
            ip: "127.0.0.1".into(),
        }]
    );
}

// ---- Phase 1a Task 12b: broker grants ----

#[tokio::test]
async fn net_needs_grant() {
    let server = ScriptedServer::start(vec![ok_route("/g"), ok_route("/g2")]).await;
    let o = server.origin();
    let broker = granted_broker(&[]);
    let v = run(
        host_broker(broker.clone(), vec![], vec![]),
        &o,
        &catching(r#"await fetch(origin + "/g")"#),
    )
    .await;
    assert_refused(&v, "CapabilityRequired");
    assert!(
        v["message"]
            .as_str()
            .unwrap()
            .starts_with(&format!("CapabilityRequired: read {}", net(&o))),
        "{v}"
    );
    // Owner answer 8: the fetch names no tool call (no signal), so no card; the text says how
    // a tool names its call.
    assert!(
        v["message"]
            .as_str()
            .unwrap()
            .ends_with(pidroid_core::egress::NO_CALL_HINT),
        "{v}"
    );
    assert!(broker.pending().unwrap().is_empty());
    assert!(server.requests().is_empty());

    grant(&broker, net(&o), Mode::Allow, GrantScope::Always);
    let v = run(
        host_broker(broker, vec![], vec![]),
        &o,
        r#"const res = await fetch(origin + "/g2"); return await res.text();"#,
    )
    .await;
    assert_eq!(v, json!("ok"));
    assert_eq!(server.requests().len(), 1);
}

/// A lease covers every hop of every `fetch_open` that names its tool call (ruling O9).
#[tokio::test]
async fn lease_covers_redirects_and_repeats() {
    let server = ScriptedServer::start(vec![
        (
            "/r",
            vec![
                vec![Step::Redirect(302, "/r".into())],
                vec![Step::Chunk(b"ok".to_vec()), Step::End],
            ],
        ),
        ok_route("/land"),
    ])
    .await;
    let o = server.origin();
    let broker = granted_broker(&[]);
    let k = lease_net(&broker, "t1", &o);
    let v = run(
        host_broker(broker, vec![], vec![]),
        &o,
        &format!(
            r#"{RAW_OPEN}
               const first = await open("/r", {k});
               const second = await open("/land", {k});
               return {{ first, second, none: await refusal(open("/land")), other: await refusal(open("/land", "t2")) }};"#
        ),
    )
    .await;
    assert_eq!(v["first"], json!({"url": format!("{o}/r"), "text": "ok"}));
    assert_eq!(
        v["second"],
        json!({"url": format!("{o}/land"), "text": "ok"})
    );
    for k in ["none", "other"] {
        assert!(
            v[k].as_str().unwrap().starts_with("CapabilityRequired:"),
            "{v}"
        );
    }
    let paths: Vec<String> = server.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/r", "/r", "/land"]);
}

/// `fetch_open`'s `call` is the lease token the gate minted: the task id names nothing.
#[tokio::test]
async fn fetch_lease_needs_the_token() {
    let server = ScriptedServer::start(vec![ok_route("/a")]).await;
    let o = server.origin();
    let broker = granted_broker(&[]);
    let k = lease_net(&broker, "t1", &o);
    let v = run(
        host_broker(broker, vec![], vec![]),
        &o,
        &format!(
            r#"{RAW_OPEN}
               return {{ task: await refusal(open("/a", "t1")), token: (await open("/a", {k})).text }};"#
        ),
    )
    .await;
    assert!(
        v["task"]
            .as_str()
            .unwrap()
            .starts_with("CapabilityRequired:"),
        "{v}"
    );
    assert_eq!(v["token"], json!("ok"));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn model_origin_via_model_grant() {
    let server = ScriptedServer::start(vec![ok_route("/v1/messages")]).await;
    let o = server.origin();
    let b = provider_binding(&[ANTHROPIC]);
    let fetch = r#"const res = await fetch("https://api.anthropic.com/v1/messages", {
                     method: "POST",
                     headers: { "x-api-key": "pidroid-secret:provider-anthropic" },
                     body: "{}",
                   });
                   return await res.text();"#;

    // No `net:` grant: the provider origin is reached through `model:anthropic` (default allow).
    let broker = granted_broker(&[]);
    let v = run(
        host_broker(
            broker.clone(),
            vec![b.clone()],
            vec![(ANTHROPIC.into(), o.clone())],
        ),
        &o,
        fetch,
    )
    .await;
    assert_eq!(v, json!("ok"));
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0]
        .headers
        .contains(&("x-api-key".into(), SECRET.into())));

    // A deny grant on `call /model/anthropic` refuses it.
    broker
        .admin()
        .set(spec(
            Verb::Call,
            path::model("anthropic").unwrap(),
            Mode::Deny,
            GrantScope::Always,
        ))
        .unwrap();
    let v = run(
        host_broker(broker, vec![b], vec![(ANTHROPIC.into(), o.clone())]),
        &o,
        &catching(&format!("await (async () => {{ {fetch} }})()")),
    )
    .await;
    assert_refused(&v, "CapabilityDenied");
    assert_eq!(server.requests().len(), 1);
}

// ---- Task 12b fix round 1 ----

/// `n` scripted `ok` answers on `path`.
fn ok_routes(path: &'static str, n: usize) -> (&'static str, Vec<Vec<Step>>) {
    let scripts = (0..n)
        .map(|_| vec![Step::Chunk(b"ok".to_vec()), Step::End])
        .collect();
    (path, scripts)
}

/// JS `get(url, call, init)`: `fetch(url, init)` naming tool call lease token `call` by a signal
/// bound to it (the lookup set here, as the bundle sets it), and `{url, status, text}` of its
/// response, or the refusal text. `signalOf(call)` is that signal.
const FOLLOW: &str = r#"const bound = new Map();
  const tokens = new WeakMap();
  globalThis.__pidroidSetCallLookup((s) => tokens.get(s));
  function signalOf(call) {
    if (!bound.has(call)) {
      const c = new AbortController();
      bound.set(call, c);
      tokens.set(c.signal, call);
    }
    return bound.get(call).signal;
  }
  async function get(url, call, init = {}) {
    try {
      const res = await fetch(url, { ...init, signal: signalOf(call) });
      return { url: res.url, status: res.status, text: await res.text() };
    } catch (e) { return String(e.message); }
  }"#;

/// The lease token of a live tool call `task` that declared nothing, as a JS string literal.
fn live_call(broker: &Broker, task: &str) -> String {
    match broker.gate(task, None, None, "fetch", &[], None).unwrap() {
        GateVerdict::Allow { lease } => json!(lease).to_string(),
        v => panic!("expected Allow, got {v:?}"),
    }
}

/// Answers the next `n` cards `broker` files with `answer`, in order, and returns them; calls
/// `before` with each card first.
async fn answer_cards(
    broker: &Broker,
    n: usize,
    answer: ApprovalAnswer,
    before: impl Fn(&PendingApproval),
) -> Vec<PendingApproval> {
    let mut cards = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while cards.len() < n {
            match broker.pending().unwrap().into_iter().next() {
                Some(card) => {
                    before(&card);
                    broker.answer(&card.id, answer).unwrap();
                    cards.push(card);
                }
                None => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("only {} of {n} cards filed", cards.len()));
    cards
}

/// Plan 2c Task 4: a followed redirect into another origin asks on the call's card and waits;
/// each new origin asks its own card. (Origins are rewritten to the mocks, so no hop is a
/// local-network one.)
#[tokio::test]
async fn follow_hop_asks_per_origin() {
    let third = ScriptedServer::start(vec![ok_route("/c")]).await;
    let second = ScriptedServer::start(vec![(
        "/b",
        vec![vec![Step::Redirect(302, "http://c.test/c".into())]],
    )])
    .await;
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![Step::Redirect(302, "http://b.test/b".into())]],
    )])
    .await;
    let rewrites = vec![
        ("http://a.test".to_string(), first.origin()),
        ("http://b.test".to_string(), second.origin()),
        ("http://c.test".to_string(), third.origin()),
    ];
    let broker = granted_broker(&["http://a.test"]);
    let k = live_call(&broker, "t1");
    let src = format!(r#"{FOLLOW} return await get("http://a.test/start", {k});"#);
    let (v, cards) = tokio::join!(
        run(
            host_broker(broker.clone(), vec![], rewrites),
            "http://a.test",
            &src,
        ),
        answer_cards(&broker, 2, ApprovalAnswer::Allow(GrantScope::Once), |_| {
            assert!(
                third.requests().is_empty(),
                "nothing sent before the answer"
            );
        }),
    );
    assert_eq!(v["text"], json!("ok"), "{v}");
    assert_eq!(v["url"], json!("http://c.test/c"), "{v}");
    let asked: Vec<Request> = cards.iter().map(|c| c.request.clone()).collect();
    assert_eq!(
        asked,
        vec![
            hop_request("http://b.test/b"),
            hop_request("http://c.test/c")
        ]
    );
    for c in &cards {
        assert_eq!((c.task_id.as_str(), c.tool.as_str()), ("t1", "fetch"));
        assert!(!c.local_network && c.site_allowed, "{c:?}");
    }
    assert_eq!(
        (
            first.requests().len(),
            second.requests().len(),
            third.requests().len()
        ),
        (1, 1, 1)
    );
}

/// Owner answer 1 in `follow` mode: a hop from another origin into a private address asks a
/// local-network card (no site option, `Once` only) and, once allowed, connects to the address
/// pinned when the 3xx came back, though the name now resolves elsewhere.
#[tokio::test]
async fn follow_hop_to_private_asks_local_network_card() {
    let local = ScriptedServer::start(vec![ok_route("/x")]).await;
    let target = format!("http://lan.test:{}/x", port(&local.origin()));
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, target.clone())]],
    )])
    .await;
    let o = page.origin();
    let broker = granted_broker(&[&o]);
    // A site grant for the device does not cover a local-network hop.
    let lan = format!("http://lan.test:{}", port(&local.origin()));
    grant(&broker, net(&lan), Mode::Allow, GrantScope::Always);
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[("lan.test", "127.0.0.1")]);
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let (v, cards) = tokio::join!(
        run(egress.clone().host_fns(), &o, &src),
        answer_cards(
            &broker,
            1,
            ApprovalAnswer::Allow(GrantScope::Once),
            |card| {
                assert!(local.requests().is_empty(), "no connect before the card");
                assert!(
                    card.local_network && !card.site_allowed && card.once_allowed,
                    "{card:?}"
                );
                assert!(
                    card.description.starts_with(
                        "This redirect goes to a device on your local network (lan.test). "
                    ),
                    "{}",
                    card.description
                );
                // The name now resolves to a public address: the hop keeps its pin.
                egress.debug_set_dns("lan.test", vec!["1.2.3.4".parse().unwrap()]);
            }
        ),
    );
    assert_eq!(v["text"], json!("ok"), "{v}");
    assert_eq!(cards[0].request, hop_request(&target));
    assert_eq!(local.requests().len(), 1);
}

/// Controller ruling 4 in `follow` mode: a same-origin hop inside a pinned private device is
/// not a local-network hop. It follows the normal grant rules (here a site grant covers it, so
/// no second card) and stays pinned to the device's address.
#[tokio::test]
async fn follow_same_origin_hop_in_pinned_device_normal_rules() {
    let local = ScriptedServer::start(vec![
        ("/x", vec![vec![Step::Redirect(302, "/y".into())]]),
        ok_route("/y"),
    ])
    .await;
    let lan = format!("http://lan.test:{}", port(&local.origin()));
    let target = format!("{lan}/x");
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, target.clone())]],
    )])
    .await;
    let o = page.origin();
    let broker = granted_broker(&[&o]);
    grant(&broker, net(&lan), Mode::Allow, GrantScope::Always);
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[("lan.test", "127.0.0.1")]);
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let (v, cards) = tokio::join!(
        run(egress.clone().host_fns(), &o, &src),
        answer_cards(&broker, 1, ApprovalAnswer::Allow(GrantScope::Once), |_| {
            // The device's own hop must not re-resolve the name.
            egress.debug_set_dns("lan.test", vec!["1.2.3.4".parse().unwrap()]);
        }),
    );
    assert_eq!(v["text"], json!("ok"), "{v}");
    assert!(cards[0].local_network, "{:?}", cards[0]);
    assert!(broker.pending().unwrap().is_empty(), "one card only");
    let paths: Vec<String> = local.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/x", "/y"]);
}

/// `redirect: "manual"` in a live call returns the 3xx only: nothing is followed and nothing
/// asks for its `Location`.
#[tokio::test]
async fn manual_returns_3xx_only() {
    let other = ScriptedServer::start(vec![ok_route("/b")]).await;
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, format!("{}/b", other.origin()))]],
    )])
    .await;
    let o = page.origin();
    let broker = granted_broker(&[&o]);
    let k = live_call(&broker, "t1");
    let v = run(
        host_broker(broker.clone(), vec![], vec![]),
        &o,
        &format!(
            r#"{FOLLOW}
               const res = await fetch(origin + "/a", {{ redirect: "manual", signal: signalOf({k}) }});
               await res.body?.cancel();
               return {{ status: res.status, location: res.headers.get("location") }};"#
        ),
    )
    .await;
    assert_eq!(
        v,
        json!({"status": 302, "location": format!("{}/b", other.origin())})
    );
    assert!(broker.pending().unwrap().is_empty());
    assert!(other.requests().is_empty());
}

/// A followed 303 into another origin asks for a `GET` and drops the body; a 307 asks for the
/// same `POST` and keeps it.
#[tokio::test]
async fn follow_303_drops_body_307_keeps_it() {
    let land = ScriptedServer::start(vec![ok_route("/see"), ok_route("/temp")]).await;
    let page = ScriptedServer::start(vec![
        (
            "/see-other",
            vec![vec![Step::Redirect(303, "http://land.test/see".into())]],
        ),
        (
            "/temp",
            vec![vec![Step::Redirect(307, "http://land.test/temp".into())]],
        ),
    ])
    .await;
    let rewrites = vec![
        ("http://page.test".to_string(), page.origin()),
        ("http://land.test".to_string(), land.origin()),
    ];
    let broker = granted_broker(&["http://page.test"]);
    let k = live_call(&broker, "t1");
    let src = format!(
        r#"{FOLLOW}
           const init = {{ method: "POST", body: "data" }};
           return [await get(origin + "/see-other", {k}, init), await get(origin + "/temp", {k}, init)];"#
    );
    let (v, cards) = tokio::join!(
        run(
            host_broker(broker.clone(), vec![], rewrites),
            "http://page.test",
            &src,
        ),
        answer_cards(&broker, 2, ApprovalAnswer::Allow(GrantScope::Once), |_| {}),
    );
    assert_eq!(v[0]["text"], json!("ok"), "{v}");
    assert_eq!(v[1]["text"], json!("ok"), "{v}");
    let methods: Vec<Request> = cards.iter().map(|c| c.request.clone()).collect();
    assert_eq!(
        methods,
        vec![
            hop_request("http://land.test/see"),
            Request::net("POST", "http://land.test/temp").unwrap(),
        ]
    );
    let landed: Vec<(String, Vec<u8>)> = land
        .requests()
        .into_iter()
        .map(|r| (r.method, r.body))
        .collect();
    assert_eq!(
        landed,
        vec![
            ("GET".to_string(), vec![]),
            ("POST".to_string(), b"data".to_vec()),
        ]
    );
}

/// Preflight F15: a rerun after a restart (a new broker over the same `policy.db`, nothing in
/// memory) of a call whose followed hop into a private address asked a local-network card
/// connects to the address stored on that card's approval, not to what the name resolves to
/// now. The answer was given while stopped.
#[tokio::test]
async fn follow_local_hop_rerun_uses_stored_pin() {
    let local = ScriptedServer::start(vec![ok_route("/x")]).await;
    let target = format!("http://lan.test:{}/x", port(&local.origin()));
    let redirect = || vec![Step::Redirect(302, target.clone())];
    let page = ScriptedServer::start(vec![("/a", vec![redirect(), redirect()])]).await;
    let o = page.origin();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("policy.db");
    let open = || {
        let broker = Broker::new(
            pidroid_core::policy::PolicyStore::open(&db).unwrap(),
            pidroid_core::broker::capability::Defaults {
                model_providers: std::sync::RwLock::new(Arc::new(vec!["anthropic".into()])),
                ..Default::default()
            },
            Arc::new(pidroid_core::broker::SystemClock),
        );
        grant(&broker, net(&o), Mode::Allow, GrantScope::Always);
        broker
    };

    // The first run asks the local-network card; PiDroid stops while it waits.
    let broker = open();
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[("lan.test", "127.0.0.1")]);
    let stop = async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while broker.waiting_tasks().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        broker.release_waiters();
    };
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let (v, ()) = tokio::join!(run(egress.host_fns(), &o, &src), stop);
    assert_eq!(
        v,
        json!(format!(
            "CapabilityRequired: {}",
            pidroid_core::broker::ENDED_BEFORE_ANSWER
        ))
    );
    let card = broker.pending().unwrap().pop().unwrap();
    assert!(card.local_network, "{card:?}");
    drop(broker);

    // Answered while stopped; the rerun runs on a fresh broker, and the name now resolves to a
    // public address.
    let broker = open();
    broker
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[("lan.test", "1.2.3.4")]);
    let v = run(
        egress.host_fns(),
        &o,
        &format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#),
    )
    .await;
    assert_eq!(v["text"], json!("ok"), "{v}");
    assert!(broker.pending().unwrap().is_empty(), "no second card");
    assert_eq!(local.requests().len(), 1);
}

#[tokio::test]
async fn model_origin_redirect_to_other_origin_refused() {
    let other = ScriptedServer::start(vec![ok_route("/x")]).await;
    let x = other.origin();
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![vec![Step::Redirect(307, format!("{x}/x"))]],
    )])
    .await;
    let m = model.origin();
    let b = provider_binding(&[ANTHROPIC]);
    let v = run(
        host_broker(granted_broker(&[]), vec![b], vec![(ANTHROPIC.into(), m.clone())]),
        &m,
        &catching(
            r#"await fetch("https://api.anthropic.com/v1/messages", { method: "POST", headers: { "x-api-key": "pidroid-secret:provider-anthropic" }, body: "{}" })"#,
        ),
    )
    .await;
    assert_refused(&v, "CapabilityRequired");
    assert_eq!(model.requests().len(), 1);
    assert!(other.requests().is_empty());
}

#[tokio::test]
async fn scheme_change_authorized_afresh() {
    let server = ScriptedServer::start(vec![ok_route("/x")]).await;
    let o = server.origin();
    let https = o.replacen("http://", "https://", 1);
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![Step::Redirect(302, format!("{https}/x"))]],
    )])
    .await;
    // The same host (and port) over https is another origin: the http grant does not cover
    // it, even an `Always` one.
    let a = first.origin();
    let broker = granted_broker(&[&a, &o]);
    let v = run(
        host_broker(broker, vec![], vec![]),
        &a,
        &catching(r#"await fetch(origin + "/start")"#),
    )
    .await;
    assert_refused(&v, "CapabilityRequired");
    assert!(
        v["message"]
            .as_str()
            .unwrap()
            .starts_with(&format!("CapabilityRequired: read {}", net(&https))),
        "{v}"
    );
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn placeholder_refusal_under_a_lease() {
    let server = ScriptedServer::start(vec![ok_route("/p")]).await;
    let o = server.origin();
    let broker = granted_broker(&[]);
    let k = lease_net(&broker, "t1", &o);
    let v = run(
        host_broker(broker, vec![binding(&[&o], "x-api-key", "")], vec![]),
        &o,
        &format!(
            r#"{RAW_OPEN}
               const first = await refusal(open("/p", {k}, [["x-other", "pidroid-secret:anthropic"]]));
               const second = await open("/p", {k});
               return {{ first, second: second.text }};"#
        ),
    )
    .await;
    assert!(
        v["first"]
            .as_str()
            .unwrap()
            .starts_with("PlaceholderMisuse:"),
        "{v}"
    );
    assert_eq!(v["second"], json!("ok"));
    assert_eq!(server.requests().len(), 1);
}

/// A provider's key goes only on its model route: another origin of its binding is refused
/// before any grant is checked (plan 2g Task 2, fix round 1).
#[tokio::test]
async fn provider_binding_other_origin_refused() {
    let server = ScriptedServer::start(vec![ok_route("/o")]).await;
    let o = server.origin();
    let b = provider_binding(&[ANTHROPIC, &o]);
    let v = run(
        host_broker(granted_broker(&[]), vec![b], vec![]),
        &o,
        &catching(
            r#"await fetch(origin + "/o", { headers: { "x-api-key": "pidroid-secret:provider-anthropic" } })"#,
        ),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
    assert!(server.requests().is_empty());
}

/// `fetch_open` through the agent's live host table; `Err` is the message JS would see.
async fn agent_fetch(agent: &Agent, url: &str, secret: &str) -> Result<Value, String> {
    let args = json!({
        "method": "GET",
        "url": url,
        "headers": [["x-extra-key", format!("pidroid-secret:{secret}")]],
        "body": null,
    });
    agent
        .debug_host_call("fetch_open", args.to_string().into())
        .await
        .map(|v| serde_json::from_str(&v.json).unwrap())
}

fn extra(origins: &[&str]) -> SecretBinding {
    SecretBinding {
        name: "extra".into(),
        origins: origins.iter().map(|s| s.to_string()).collect(),
        auths: vec![AuthSlot {
            user: None,
            header: "x-extra-key".into(),
            prefix: String::new(),
        }],
        method: "api_key".into(),
    }
}

fn extra_key(reqs: &[test_support::Recorded]) -> Vec<String> {
    reqs.iter()
        .flat_map(|r| r.headers.iter())
        .filter(|(k, _)| k == "x-extra-key")
        .map(|(_, v)| v.clone())
        .collect()
}

#[tokio::test]
async fn removed_secret_not_substituted() {
    let server = ScriptedServer::start(vec![ok_routes("/e", 2)]).await;
    let o = server.origin();
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::start(test_config(dir.path(), "http://127.0.0.1:9"))
        .await
        .unwrap();
    for g in origin_specs(&o, Mode::Allow, GrantScope::Always) {
        agent.grants().set(g).unwrap();
    }
    agent.secrets().set(extra(&[&o]), "extra-value").unwrap();
    agent_fetch(&agent, &format!("{o}/e"), "extra")
        .await
        .unwrap();
    assert_eq!(extra_key(&server.requests()), vec!["extra-value"]);

    agent.secrets().remove("extra").unwrap();
    let err = agent_fetch(&agent, &format!("{o}/e"), "extra")
        .await
        .unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    assert_eq!(server.requests().len(), 1, "nothing sent after removal");
    agent.close().await.unwrap();
}

/// Removing a built-in's key at run time closes its route and its `model:` default from the
/// next request on (plan 2g Task 2, fix round 1; Task 4 makes this live for every change).
#[tokio::test]
async fn removed_provider_key_closes_route() {
    let Some(row) = keyed_row() else { return };
    let server = ScriptedServer::start(vec![ok_routes("/v1/models", 2)]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::start(test_config(dir.path(), &server.origin()))
        .await
        .unwrap();
    let origin = builtin(&row.id).unwrap().api_key().unwrap().origin;
    // A model request names its provider (Phase 2i, Q16): by its key while it has one (Phase 4
    // Task 9, F3(c): the tag alone is refused then), by the tag once the key is gone.
    let fetch = |named: Option<Value>| {
        let headers = match named {
            Some(h) => json!([h]),
            None => json!([]),
        };
        let args = json!({
            "method": "GET",
            "url": format!("{origin}/v1/models"),
            "headers": headers,
            "body": null,
        });
        let agent = &agent;
        async move {
            agent
                .debug_host_call("fetch_open", args.to_string().into())
                .await
        }
    };
    let model = json!({"verb": "call", "path": format!("/model/{}", row.id)});
    fetch(Some(key_header(&row.id))).await.unwrap();
    assert_eq!(gate(&agent, "t1", json!([model])).await["verdict"], "allow");

    agent.secrets().remove(&secret_name(&row.id)).unwrap();
    // Naming the provider: it has no route now.
    let err = fetch(Some(json!(["x-pidroid-provider", row.id])))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        format!(
            "CapabilityDenied: {origin}: provider {} is not configured",
            row.id
        )
    );
    // Naming none: an ordinary request to the origin, which needs a `net` grant.
    let err = fetch(None).await.unwrap_err();
    assert!(err.starts_with("CapabilityRequired:"), "{err}");
    assert!(err.contains(net(&origin).as_str()), "{err}");
    assert_eq!(gate(&agent, "t2", json!([model])).await["verdict"], "deny");
    assert_eq!(server.requests().len(), 1);
    agent.close().await.unwrap();
}

#[tokio::test]
async fn narrowed_binding_stops_at_dropped_origin() {
    let kept = ScriptedServer::start(vec![ok_routes("/k", 2)]).await;
    let dropped = ScriptedServer::start(vec![ok_routes("/d", 2)]).await;
    let (k, d) = (kept.origin(), dropped.origin());
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::start(test_config(dir.path(), "http://127.0.0.1:9"))
        .await
        .unwrap();
    for o in [&k, &d] {
        for g in origin_specs(o, Mode::Allow, GrantScope::Always) {
            agent.grants().set(g).unwrap();
        }
    }
    agent
        .secrets()
        .set(extra(&[&k, &d]), "extra-value")
        .unwrap();
    agent_fetch(&agent, &format!("{d}/d"), "extra")
        .await
        .unwrap();
    assert_eq!(extra_key(&dropped.requests()), vec!["extra-value"]);

    agent.secrets().set(extra(&[&k]), "extra-value").unwrap();
    let err = agent_fetch(&agent, &format!("{d}/d"), "extra")
        .await
        .unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    assert_eq!(
        dropped.requests().len(),
        1,
        "nothing sent to the dropped origin"
    );
    agent_fetch(&agent, &format!("{k}/k"), "extra")
        .await
        .unwrap();
    assert_eq!(extra_key(&kept.requests()), vec!["extra-value"]);
    agent.close().await.unwrap();
}

/// `fetch_read` and `fetch_abort` take no buffers (fix round 1, Minor 4).
#[tokio::test]
async fn read_and_abort_refuse_buffers() {
    let fns = host(&[], vec![], vec![]);
    for name in ["fetch_read", "fetch_abort"] {
        let err = fns[name](pidroid_core::runtime::Message {
            json: json!({"id": 1}).to_string(),
            bufs: vec![vec![1]],
        })
        .await
        .unwrap_err();
        assert!(err.starts_with("BadHandle:"), "{name}: {err}");
    }
}

// ---- `redirect: "manual"` (the Fetch standard's) and redirect hops ----

/// `redirect: "manual"` returns the 3xx itself, with its `Location` made absolute; nothing is
/// followed.
#[tokio::test]
async fn manual_redirect_returns_hop() {
    let server = ScriptedServer::start(vec![
        ("/a", vec![vec![Step::Redirect(302, "/b".into())]]),
        ok_route("/b"),
    ])
    .await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        r#"const res = await fetch(origin + "/a", { redirect: "manual" });
           await res.body?.cancel();
           return { status: res.status, location: res.headers.get("location"), redirected: res.redirected, url: res.url };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"status": 302, "location": format!("{o}/b"), "redirected": false, "url": format!("{o}/a")})
    );
    let paths: Vec<String> = server.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a"]);
}

/// A placeholder in a manual `Location` is refused like a followed one.
#[tokio::test]
async fn manual_redirect_placeholder_location_refused() {
    let server = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(
            302,
            format!("/b?k={}", pidroid_core::egress::PLACEHOLDER_MARKER),
        )]],
    )])
    .await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        &catching(r#"await fetch(origin + "/a", { redirect: "manual" })"#),
    )
    .await;
    assert_refused(&v, "PlaceholderMisuse");
}

/// The shim throws for a mode other than `follow`, `manual` and `error` before sending; Rust
/// takes only `follow` and `manual` and refuses any other mode sent raw (the shim serves `error`
/// over `manual`).
#[tokio::test]
async fn bad_redirect_mode_refused() {
    let server = ScriptedServer::start(vec![ok_route("/a")]).await;
    let o = server.origin();
    let v = run(
        host(&[&o], vec![], vec![]),
        &o,
        r#"let shim = null;
           try { await fetch(origin + "/a", { redirect: "bogus" }); } catch (e) { shim = e.name; }
           let raw = null;
           const arg = { method: "GET", url: origin + "/a", headers: [], body: null, redirect: "error" };
           try { await __host.fetch_open(JSON.stringify(arg), []); } catch (e) { raw = String(e.message); }
           return { shim, raw };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"shim": "TypeError", "raw": "Network: bad redirect mode"})
    );
    assert!(server.requests().is_empty());
}

/// An egress over `broker` with `dns` overrides.
fn egress_dns(broker: Arc<Broker>, dns: &[(&str, &str)]) -> Arc<Egress> {
    Arc::new(Egress::new(EgressConfig {
        dns_overrides: dns
            .iter()
            .map(|(h, ip)| (h.to_string(), ip.parse::<IpAddr>().unwrap()))
            .collect(),
        ..EgressConfig::new(Arc::new(RecordingSink::default()), broker)
    }))
}

/// The page request (`GET <url>`, `read` on its path) of a redirect hop.
fn hop_request(url: &str) -> Request {
    Request::net("GET", url).unwrap()
}

/// What a refusal of the page request for `url` names: `read <path of url>`.
fn page_text(url: &str) -> String {
    hop_request(url).to_string()
}

/// Plan 2c Task 5 (preflight F1): with the `web_fetch` hop loop gone, a manual redirect's
/// `Location` is not resolved or pinned, even to a private literal, and asks nothing. A fetch of
/// it is an ordinary new request: no grant covers it, so it asks a page card (not a
/// local-network one), and once allowed connects to the origin the user approved.
#[tokio::test]
async fn manual_location_fetch_is_an_ordinary_request() {
    let local = ScriptedServer::start(vec![ok_route("/x")]).await;
    let target = format!("{}/x", local.origin());
    assert!(target.starts_with("http://127.0.0.1:"), "{target}");
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, target.clone())]],
    )])
    .await;
    let o = page.origin();
    let broker = granted_broker(&[&o]);
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[]);
    let v = run(
        egress.clone().host_fns(),
        &o,
        &format!(
            r#"{FOLLOW}
               const res = await fetch(origin + "/a", {{ redirect: "manual", signal: signalOf({k}) }});
               await res.body?.cancel();
               return {{ status: res.status, location: res.headers.get("location") }};"#
        ),
    )
    .await;
    assert_eq!(v, json!({"status": 302, "location": target}));
    assert!(broker.pending().unwrap().is_empty(), "nothing asked");
    let src = format!(r#"{FOLLOW} return await get({target:?}, {k});"#);
    let (v, cards) = tokio::join!(
        run(egress.host_fns(), &o, &src),
        answer_cards(
            &broker,
            1,
            ApprovalAnswer::Allow(GrantScope::Once),
            |card| {
                assert!(local.requests().is_empty(), "no connect before the card");
                assert!(
                    !card.local_network && card.site_allowed && card.once_allowed,
                    "{card:?}"
                );
                assert!(
                    !card.description.contains("local network"),
                    "{}",
                    card.description
                );
            }
        ),
    );
    assert_eq!(v["text"], json!("ok"), "{v}");
    assert_eq!(cards[0].request, hop_request(&target));
    assert_eq!(local.requests().len(), 1);
}

/// Owner answer 1 and controller rulings 2 and 3, in `follow` mode for a private literal: the
/// hop's local-network card takes only `Allow(Once)` or `Deny(Once)`, a site grant for the
/// device does not cover it, and a Deny is `CapabilityDenied` with nothing sent there.
#[tokio::test]
async fn follow_hop_to_private_literal_card_takes_once_or_deny() {
    let local = ScriptedServer::start(vec![ok_route("/x")]).await;
    let target = format!("{}/x", local.origin());
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, target.clone())]],
    )])
    .await;
    let o = page.origin();
    let broker = granted_broker(&[&o]);
    // A site grant for the local origin does not cover the pinned hop.
    grant(
        &broker,
        net(&local.origin()),
        Mode::Allow,
        GrantScope::Always,
    );
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[]);
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let (v, cards) = tokio::join!(
        run(egress.host_fns(), &o, &src),
        answer_cards(&broker, 1, ApprovalAnswer::Deny(GrantScope::Once), |card| {
            assert!(
                card.local_network && !card.site_allowed && card.once_allowed,
                "{card:?}"
            );
            assert!(
                card.description.starts_with(
                    "This redirect goes to a device on your local network (127.0.0.1). "
                ),
                "{}",
                card.description
            );
            for answer in [
                ApprovalAnswer::AllowSite(GrantScope::Once),
                ApprovalAnswer::Allow(GrantScope::OneHour),
                ApprovalAnswer::Allow(GrantScope::Always),
                ApprovalAnswer::Deny(GrantScope::Always),
            ] {
                let err = broker.answer(&card.id, answer).unwrap_err();
                assert!(
                    err.to_string().contains("local network"),
                    "{answer:?}: {err}"
                );
            }
        }),
    );
    let msg = v.as_str().unwrap_or_else(|| panic!("{v}"));
    assert!(
        msg.starts_with(&format!(
            "CapabilityDenied: Denied by the user: {}",
            page_text(&target)
        )),
        "{msg}"
    );
    assert_eq!(cards[0].request, hop_request(&target));
    assert!(local.requests().is_empty(), "nothing sent to the device");
}

/// Task 5 review M2: a hop's deny reads as the first card's deny says who decided it. A deny
/// answer to the hop's card is "Denied by the user"; a deny grant for the hop's origin refuses it
/// with no card as "Blocked by a permission setting".
#[tokio::test]
async fn hop_deny_says_who_decided() {
    for by_grant in [false, true] {
        let other = ScriptedServer::start(vec![ok_route("/b")]).await;
        let page = ScriptedServer::start(vec![(
            "/a",
            vec![vec![Step::Redirect(302, "http://b.test/b".into())]],
        )])
        .await;
        let rewrites = vec![
            ("http://a.test".to_string(), page.origin()),
            ("http://b.test".to_string(), other.origin()),
        ];
        let broker = granted_broker(&["http://a.test"]);
        if by_grant {
            grant(
                &broker,
                net("http://b.test"),
                Mode::Deny,
                GrantScope::Always,
            );
        }
        let k = live_call(&broker, "t1");
        let src = format!(r#"{FOLLOW} return await get("http://a.test/a", {k});"#);
        let host = host_broker(broker.clone(), vec![], rewrites);
        let v = if by_grant {
            run(host, "http://a.test", &src).await
        } else {
            let (v, _) = tokio::join!(
                run(host, "http://a.test", &src),
                answer_cards(&broker, 1, ApprovalAnswer::Deny(GrantScope::Once), |_| {}),
            );
            v
        };
        let who = if by_grant {
            "Blocked by a permission setting"
        } else {
            "Denied by the user"
        };
        assert_eq!(
            v,
            json!(format!("CapabilityDenied: {who}: read /net/http/test.b/b"))
        );
        assert!(broker.pending().unwrap().is_empty());
        assert!(other.requests().is_empty());
    }
}

/// Final review T10 R1, in `follow` mode: the card of a same-origin hop inside a pinned private
/// device keeps its normal page and site options (it is not `local_network`), and its
/// description still says the hop goes to a device on the local network, so the user sees that
/// before granting the site. A page that is not pinned keeps its plain description.
#[tokio::test]
async fn same_origin_hop_inside_pinned_device_card_names_the_device() {
    let local = ScriptedServer::start(vec![
        ("/x", vec![vec![Step::Redirect(302, "/y".into())]]),
        ok_route("/y"),
    ])
    .await;
    let target = format!("{}/x", local.origin());
    let next = format!("{}/y", local.origin());
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, target.clone())]],
    )])
    .await;
    let o = page.origin();
    let broker = granted_broker(&[]);
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[]);
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let (v, cards) = tokio::join!(
        run(egress.host_fns(), &o, &src),
        answer_cards(&broker, 3, ApprovalAnswer::Allow(GrantScope::Once), |_| {}),
    );
    assert_eq!(v["text"], json!("ok"), "{v}");
    let requests: Vec<&Request> = cards.iter().map(|c| &c.request).collect();
    assert_eq!(
        requests,
        vec![
            &hop_request(&format!("{o}/a")),
            &hop_request(&target),
            &hop_request(&next)
        ]
    );
    let shape = |c: &PendingApproval| (c.local_network, c.site_allowed, c.once_allowed);
    // The plain page.
    assert_eq!(shape(&cards[0]), (false, true, true));
    assert!(
        !cards[0].description.contains("local network"),
        "{}",
        cards[0].description
    );
    // The hop into the device, then the device's own redirect.
    assert_eq!(shape(&cards[1]), (true, false, true));
    assert_eq!(shape(&cards[2]), (false, true, true));
    for card in &cards[1..] {
        assert!(
            card.description
                .starts_with("This redirect goes to a device on your local network (127.0.0.1). "),
            "{}",
            card.description
        );
    }
    let paths: Vec<String> = local.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/x", "/y"]);
}

/// Final review T10 R3, in `follow` mode: a storage error while a hop's stored pin is looked
/// up is a `Storage` error, not a "no pinned address" permission denial. It still fails
/// closed: nothing is sent to the hop.
#[tokio::test]
async fn hop_pin_storage_error_is_not_a_denial() {
    let local = ScriptedServer::start(vec![ok_route("/x")]).await;
    let target = format!("{}/x", local.origin());
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, target.clone())]],
    )])
    .await;
    let o = page.origin();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("policy.db");
    let broker = Broker::new(
        pidroid_core::policy::PolicyStore::open(&db).unwrap(),
        pidroid_core::broker::capability::Defaults {
            model_providers: std::sync::RwLock::new(Arc::new(vec!["anthropic".into()])),
            ..Default::default()
        },
        Arc::new(pidroid_core::broker::SystemClock),
    );
    grant(&broker, net(&o), Mode::Allow, GrantScope::Always);
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[]);
    // Break the column the pin lookup reads (the grants and leases still read fine).
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("ALTER TABLE approvals RENAME COLUMN pinned_ip TO pinned_gone")
        .unwrap();
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let v = run(egress.host_fns(), &o, &src).await;
    let msg = v.as_str().unwrap_or_else(|| panic!("{v}"));
    assert!(msg.starts_with("Storage: "), "{msg}");
    assert!(local.requests().is_empty(), "failed closed");
}

/// Review ⚠️ (Task 5): a local-network hop whose stored approval has no valid pinned address
/// (missing, or not an IP) fails closed: a rerun of the call's identical hop is refused
/// `CapabilityDenied` before anything is sent, and no fresh DNS answer or new card stands in.
#[tokio::test]
async fn local_hop_without_stored_pin_fails_closed() {
    for broken in ["NULL", "'not-an-ip'"] {
        let local = ScriptedServer::start(vec![ok_route("/x")]).await;
        let target = format!("{}/x", local.origin());
        let page = ScriptedServer::start(vec![(
            "/a",
            (0..2)
                .map(|_| vec![Step::Redirect(302, target.clone())])
                .collect(),
        )])
        .await;
        let o = page.origin();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("policy.db");
        let broker = Broker::new(
            pidroid_core::policy::PolicyStore::open(&db).unwrap(),
            pidroid_core::broker::capability::Defaults {
                model_providers: std::sync::RwLock::new(Arc::new(vec!["anthropic".into()])),
                ..Default::default()
            },
            Arc::new(pidroid_core::broker::SystemClock),
        );
        grant(&broker, net(&o), Mode::Allow, GrantScope::Always);
        let k = live_call(&broker, "t1");
        let egress = egress_dns(broker.clone(), &[]);
        let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
        // The first run asks the local-network card, which stores the pin.
        let (v, cards) = tokio::join!(
            run(egress.clone().host_fns(), &o, &src),
            answer_cards(&broker, 1, ApprovalAnswer::Allow(GrantScope::Once), |c| {
                assert!(c.local_network, "{c:?}");
            }),
        );
        assert_eq!(v["text"], json!("ok"), "{v}");
        assert_eq!(cards[0].request, hop_request(&target));
        assert_eq!(local.requests().len(), 1);
        // The stored pin is lost.
        let changed = rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                &format!("UPDATE approvals SET pinned_ip = {broken} WHERE local_network = 1"),
                [],
            )
            .unwrap();
        assert_eq!(changed, 1);
        // The call's rerun of the same hop is refused, with nothing sent and no new card.
        let v = run(egress.host_fns(), &o, &src).await;
        let msg = v.as_str().unwrap_or_else(|| panic!("{v}"));
        assert!(
            msg.starts_with(&format!("CapabilityDenied: {}", page_text(&target)))
                && msg.contains("no pinned address"),
            "{broken}: {msg}"
        );
        assert_eq!(local.requests().len(), 1, "{broken}: failed closed");
        assert!(broker.pending().unwrap().is_empty());
    }
}

/// A followed hop whose host resolves to a public address is not pinned: it asks an ordinary
/// page card, and the SSRF filter still checks the address it connects to, so a name that
/// resolves to a private address by then is blocked.
#[tokio::test]
async fn follow_public_hop_not_pinned() {
    let target = "http://public.test:9/x";
    let page =
        ScriptedServer::start(vec![("/a", vec![vec![Step::Redirect(302, target.into())]])]).await;
    let o = page.origin();
    let broker = granted_broker(&[&o]);
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[("public.test", "1.2.3.4")]);
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let (v, cards) = tokio::join!(
        run(egress.clone().host_fns(), &o, &src),
        answer_cards(
            &broker,
            1,
            ApprovalAnswer::Allow(GrantScope::Once),
            |card| {
                assert!(!card.local_network && card.site_allowed, "{card:?}");
                assert!(
                    !card.description.contains("local network"),
                    "{}",
                    card.description
                );
                egress.debug_set_dns("public.test", vec!["10.0.0.1".parse().unwrap()]);
            }
        ),
    );
    let msg = v.as_str().unwrap_or_else(|| panic!("{v}"));
    assert!(msg.starts_with("SsrfBlocked: public.test"), "{msg}");
    assert_eq!(cards[0].request, hop_request(target));
}

/// Task 4 review R3: aborting a fetch that waits on its card cancels the card (as an aborted
/// VFS, device or surface host call's), so a later answer runs nothing, though the call itself
/// is still live; while the runtime closes the card stays pending for the call's rerun.
#[tokio::test]
async fn fetch_abort_cancels_card_unless_closing() {
    for closing in [false, true] {
        let other = ScriptedServer::start(vec![ok_route("/b")]).await;
        let page = ScriptedServer::start(vec![(
            "/a",
            vec![vec![Step::Redirect(302, "http://b.test/b".into())]],
        )])
        .await;
        let rewrites = vec![
            ("http://a.test".to_string(), page.origin()),
            ("http://b.test".to_string(), other.origin()),
        ];
        let broker = granted_broker(&["http://a.test"]);
        let k = live_call(&broker, "t1");
        broker.set_closing(closing);
        let mut host = host_broker(broker.clone(), vec![], rewrites);
        // `card_filed()` resolves once the hop's card is pending and its host call waits on it: an
        // abort before that finds no waiter, and `wait_ended()` would pass at once.
        let b = broker.clone();
        let filed: HostFn = pidroid_core::runtime::json_host_fn(move |_| {
            let b = b.clone();
            async move {
                while b.pending().unwrap().is_empty() || b.waiting_tasks().is_empty() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Ok("null".to_string())
            }
        });
        host.insert("card_filed".into(), filed);
        // `wait_ended()` resolves once no host call waits on a card: the runtime stays up until
        // Rust has seen the abort (dropping the runtime instead drops the wait, as a close does).
        let b = broker.clone();
        let ended: HostFn = pidroid_core::runtime::json_host_fn(move |_| {
            let b = b.clone();
            async move {
                while !b.waiting_tasks().is_empty() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Ok("null".to_string())
            }
        });
        host.insert("wait_ended".into(), ended);
        let src = format!(
            r#"{FOLLOW}
               const c = new AbortController();
               const signal = AbortSignal.any([signalOf({k}), c.signal]);
               __host.card_filed("null").then(() => c.abort());
               try {{ await fetch("http://a.test/a", {{ signal }}); return "ok"; }}
               catch (e) {{ await __host.wait_ended("null"); return String(e.name); }}"#
        );
        let v = run(host, "http://a.test", &src).await;
        assert_eq!(v, json!("AbortError"), "closing {closing}");
        // The shim rejects at once; Rust ends the wait, then cancels the card (or keeps it).
        let card = eventually("the card's cancel", || async {
            if !broker.waiting_tasks().is_empty() {
                return None;
            }
            let pending = broker.pending().unwrap();
            (closing || pending.is_empty()).then_some(pending)
        })
        .await;
        if closing {
            // Nothing cancels it later either.
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(broker.pending().unwrap(), card);
            assert_eq!(card.len(), 1, "kept for the rerun");
            assert_eq!(card[0].request, hop_request("http://b.test/b"));
        } else {
            assert!(card.is_empty(), "cancelled: {card:?}");
        }
        let token: String = serde_json::from_str(&k).unwrap();
        assert!(broker.lease_task(&token).is_some(), "the call is live");
        assert!(other.requests().is_empty());
    }
}

/// Preflight P4 (app-test fix-ups Task 5): a "site and subdomains" grant covers a subdomain's
/// requests but never a local-network hop: a redirect to `lan.example.com`, which resolves to
/// a loopback address, still files its local-network card (no site, no subdomains offer), and
/// nothing connects before the answer.
#[tokio::test]
async fn subdomain_grant_does_not_cover_local_hop() {
    let target = "http://lan.example.com/x";
    let page =
        ScriptedServer::start(vec![("/a", vec![vec![Step::Redirect(302, target.into())]])]).await;
    let o = page.origin();
    let broker = granted_broker(&[&o]);
    let GateVerdict::Ask { approval_id } = broker
        .gate(
            "t0",
            None,
            None,
            "fetch",
            &[hop_request("http://example.com/")],
            None,
        )
        .unwrap()
    else {
        panic!("expected Ask");
    };
    broker
        .answer(
            &approval_id,
            ApprovalAnswer::AllowSubdomains(GrantScope::Always),
        )
        .unwrap();
    let hop = hop_request(target);
    assert_eq!(
        broker.check(&hop, None),
        Mode::Allow,
        "the grant covers the hop's request off the local network"
    );
    let k = live_call(&broker, "t1");
    let egress = egress_dns(broker.clone(), &[("lan.example.com", "127.0.0.1")]);
    let src = format!(r#"{FOLLOW} return await get(origin + "/a", {k});"#);
    let (v, cards) = tokio::join!(
        run(egress.clone().host_fns(), &o, &src),
        answer_cards(&broker, 1, ApprovalAnswer::Deny(GrantScope::Once), |card| {
            assert!(
                card.local_network && !card.site_allowed && card.domain.is_none(),
                "{card:?}"
            );
        }),
    );
    assert_eq!(cards[0].request, hop);
    assert_eq!(
        v,
        json!(format!(
            "CapabilityDenied: Denied by the user: {}",
            page_text(&target)
        ))
    );
    assert!(broker.pending().unwrap().is_empty());
}

/// Phase 4b Task 4 (class F): a hop to an open sign-in listener's socket is refused
/// `CapabilityDenied` even with `net:` allowed for it, audited as a refused `net:` use, and the
/// listener counts no request; once it closes, the ordinary rules apply again.
#[tokio::test]
async fn sign_in_listener_unreachable() {
    use futures::FutureExt;
    use pidroid_core::signin::listener::{Expect, Listener};
    let complete: pidroid_core::signin::listener::Complete = Arc::new(|_| async { false }.boxed());
    let expect = Expect {
        path: "/auth/callback".into(),
        state: None,
        need_client_id: false,
        iss: None,
        claimed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let l = Listener::bind(0, expect, "Example".into(), complete)
        .await
        .unwrap();
    let o = format!("http://localhost:{}", l.port());
    let audit = Arc::new(RecordingSink::default());
    let host = Arc::new(Egress::new(audited(&[&o], audit.clone()))).host_fns();
    let v = run(
        host,
        &o,
        &catching(r#"await fetch(origin + "/auth/callback")"#),
    )
    .await;
    assert_refused(&v, "CapabilityDenied");
    assert_eq!(
        v["message"],
        json!(format!(
            "CapabilityDenied: {}",
            pidroid_core::egress::SIGN_IN_UNREACHABLE
        ))
    );
    assert_eq!(
        audit
            .events
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.kind.clone())
            .collect::<Vec<_>>(),
        vec![AuditKind::CapabilityDenied {
            verb: "read".into(),
            path: net(&o).to_string(),
            conversation: None,
            thread: None,
        }]
    );
    assert!(!*l.ended().borrow(), "the listener counted no request");
    // Final review M6: a POST hop of a live call is audited with its own verb and the call's
    // conversation and thread.
    let audit = Arc::new(RecordingSink::default());
    let broker = granted_broker(&[&o]);
    let GateVerdict::Allow { lease } = broker
        .gate("t9", Some("8"), Some("5"), "fetch", &[], None)
        .unwrap()
    else {
        panic!("expected Allow");
    };
    let host = Arc::new(Egress::new(EgressConfig::new(audit.clone(), broker))).host_fns();
    let open = format!(
        r#"await __host.fetch_open(JSON.stringify({{ method: "POST", url: origin + "/auth/callback",
             headers: [], body: null, call: {} }}), [])"#,
        json!(lease)
    );
    let v = run(host, &o, &catching(&open)).await;
    assert_refused(&v, "CapabilityDenied");
    let denied: Vec<AuditKind> = audit
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|e| e.kind.clone())
        .filter(|k| matches!(k, AuditKind::CapabilityDenied { .. }))
        .collect();
    assert_eq!(
        denied,
        vec![AuditKind::CapabilityDenied {
            verb: "call".into(),
            path: net(&o).to_string(),
            conversation: Some("8".into()),
            thread: Some("5".into()),
        }]
    );
    assert!(!*l.ended().borrow(), "the listener counted no request");
    l.close().await;
    // Closed: an ordinary hop (nothing listens now).
    let host = Arc::new(Egress::new(audited(&[&o], audit))).host_fns();
    let v = run(
        host,
        &o,
        &catching(r#"await fetch(origin + "/auth/callback")"#),
    )
    .await;
    assert_refused(&v, "Network");
}

// ---- Phase 6a: verbs on net paths ----

/// A broker whose only grant is "Allow this site" for `origin`: `read` on its origin path.
fn site_broker(origin: &str) -> Arc<Broker> {
    let broker = granted_broker(&[]);
    broker
        .admin()
        .set(spec(
            Verb::Read,
            net(origin),
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    broker
}

/// A site grant covers reading its pages, not changing anything there: a `POST` is
/// `call /net/…`, which still asks (here, with no call to ask on, `CapabilityRequired`).
#[tokio::test]
async fn post_after_site_asks() {
    let server = ScriptedServer::start(vec![ok_route("/form")]).await;
    let o = server.origin();
    let v = run(
        host_broker(site_broker(&o), vec![], vec![]),
        &o,
        &catching(r#"await fetch(origin + "/form", { method: "POST", body: "x" })"#),
    )
    .await;
    assert_refused(&v, "CapabilityRequired");
    let want = format!(
        "CapabilityRequired: {}",
        Request::net("POST", &format!("{o}/form")).unwrap()
    );
    assert!(v["message"].as_str().unwrap().starts_with(&want), "{v}");
    assert!(want.contains(" call /net/"), "{want}");
    assert!(server.requests().is_empty());
}

/// The same site grant lets a `GET` (and a `HEAD`) of any of its pages run.
#[tokio::test]
async fn get_after_site_runs() {
    let server = ScriptedServer::start(vec![ok_route("/a"), ok_route("/b/c")]).await;
    let o = server.origin();
    let v = run(
        host_broker(site_broker(&o), vec![], vec![]),
        &o,
        r#"const a = await (await fetch(origin + "/a")).text();
           const b = await (await fetch(origin + "/b/c?q=1")).text();
           return [a, b];"#,
    )
    .await;
    assert_eq!(v, json!(["ok", "ok"]));
    let paths: Vec<String> = server.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a", "/b/c"]);
}

/// A request on a model route is `call /model/<provider>`, not a `net` use: a deny of that
/// path refuses it, naming it; no `net` grant is needed or consulted.
#[tokio::test]
async fn model_route_is_call_model() {
    let server = ScriptedServer::start(vec![ok_route("/v1/messages")]).await;
    let o = server.origin();
    let broker = granted_broker(&[]);
    broker
        .admin()
        .set(spec(
            Verb::Call,
            path::model("anthropic").unwrap(),
            Mode::Deny,
            GrantScope::Always,
        ))
        .unwrap();
    let v = run(
        host_broker(
            broker,
            vec![provider_binding(&[ANTHROPIC])],
            vec![(ANTHROPIC.into(), o.clone())],
        ),
        &o,
        &catching(
            r#"await fetch("https://api.anthropic.com/v1/messages", { method: "POST", headers: { "x-api-key": "pidroid-secret:provider-anthropic" }, body: "{}" })"#,
        ),
    )
    .await;
    assert_refused(&v, "CapabilityDenied");
    assert_eq!(
        v["message"],
        json!("CapabilityDenied: Blocked by a permission setting: call /model/anthropic")
    );
    assert!(server.requests().is_empty());
}

/// A secret needs no grant of its own (the `secret:` capability is gone): a placeholder toward
/// its binding's origin is substituted with only the page's grant; toward another origin it is
/// refused and audited `PlaceholderRefused`, with nothing sent.
#[tokio::test]
async fn secret_needs_no_grant() {
    let server = ScriptedServer::start(vec![ok_route("/s")]).await;
    let other = ScriptedServer::start(vec![ok_route("/s")]).await;
    let (o, x) = (server.origin(), other.origin());
    let audit = Arc::new(RecordingSink::default());
    let host = Arc::new(Egress::new(EgressConfig {
        secrets: EgressSecrets::new(vec![binding(&[&o], "x-api-key", "")]),
        ..audited(&[&o, &x], audit.clone())
    }))
    .host_fns();
    let v = run(
        host,
        &o,
        &format!(
            r#"const h = {{ headers: {{ "x-api-key": "pidroid-secret:anthropic" }} }};
               const ok = await (await fetch(origin + "/s", h)).text();
               let refused;
               try {{ await fetch({x:?} + "/s", h); }} catch (e) {{ refused = String(e.message); }}
               return {{ ok, refused }};"#
        ),
    )
    .await;
    assert_eq!(v["ok"], json!("ok"), "{v}");
    assert!(
        v["refused"]
            .as_str()
            .unwrap()
            .starts_with("PlaceholderMisuse:"),
        "{v}"
    );
    let sent = server.requests();
    assert_eq!(sent.len(), 1);
    assert!(sent[0]
        .headers
        .contains(&("x-api-key".into(), SECRET.into())));
    assert!(other.requests().is_empty());
    let refused: Vec<AuditKind> = audit
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|e| e.kind.clone())
        .filter(|k| matches!(k, AuditKind::PlaceholderRefused { .. }))
        .collect();
    assert_eq!(
        refused,
        vec![AuditKind::PlaceholderRefused {
            origin: x.clone(),
            place: "header:x-api-key".into(),
        }]
    );
}
