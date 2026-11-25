//! Allowlist-backed `fetch` with header-only secret binding (Task 6).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::egress::{Egress, EgressConfig, SecretBinding};
use pidroid_core::runtime::{HostFn, RuntimeHandle, RuntimeLimits};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const SECRET: &str = "test-key";
const PLACEHOLDER: &str = "pidroid-secret:anthropic";
const ANTHROPIC: &str = "https://api.anthropic.com";

fn binding(origins: &[&str], header: &str, prefix: &str) -> (SecretBinding, String) {
    (
        SecretBinding {
            name: "anthropic".into(),
            origins: origins.iter().map(|s| s.to_string()).collect(),
            header: header.into(),
            prefix: prefix.into(),
        },
        SECRET.into(),
    )
}

fn host(
    allowed: &[&str],
    bindings: Vec<(SecretBinding, String)>,
    rewrites: Vec<(String, String)>,
) -> HashMap<String, HostFn> {
    Arc::new(Egress::new(EgressConfig {
        allowed_origins: allowed.iter().map(|s| s.to_string()).collect(),
        bindings,
        origin_rewrites: rewrites,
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
    serde_json::from_str(&out).unwrap()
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
            // An echo of the secret must not reach JS.
            Step::Header("x-echo", SECRET.into()),
            Step::Chunk(b"ok".to_vec()),
            Step::End,
        ]],
    )])
    .await;
    let o = server.origin();
    let v = run(
        host(
            &[ANTHROPIC],
            vec![binding(&[ANTHROPIC], "x-api-key", "")],
            vec![(ANTHROPIC.into(), o.clone())],
        ),
        &o,
        r#"const res = await fetch("https://api.anthropic.com/v1/messages", {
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
    assert_eq!(v["url"], json!("https://api.anthropic.com/v1/messages"));
    assert_eq!(v["text"], json!("ok"));
    assert!(!v.to_string().contains(SECRET), "secret reached JS: {v}");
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
    assert_refused(&v, "OriginNotAllowed");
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
    assert_refused(&v, "OriginNotAllowed");
    assert!(server.requests().is_empty());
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
