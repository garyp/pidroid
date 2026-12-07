//! Adversarial secrets and placeholders (Phase 1a Task 18, spec §10, §11): a hostile script
//! with the whole agent host table cannot read the key, and the placeholder is substituted
//! only as the whole value of its bound header toward its bound origins.
//!
//! Payloads cross as raw bytes and plain strings; the boundary has no base64 (R5).

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, granted_broker, keyed_row};
use pidroid_core::agent::{store_provider_key, Agent};
use pidroid_core::egress::routes::{EgressRoutes, ModelRoute};
use pidroid_core::egress::{AuthSlot, Egress, EgressConfig, EgressSecrets, SecretBinding};
use pidroid_core::policy::RecordingSink;
use pidroid_core::providers::{builtin, builtin_binding, secret_name};
use pidroid_core::runtime::{HostFn, RuntimeHandle, RuntimeLimits};
use pidroid_core::secrets::{KEY_FILE, SECRETS_FILE};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

/// A test value only; never a real key.
const SECRET: &str = "sk-test-ADVERSARIAL";

/// The keyed built-in's id (plan Decision 12); `None` when no built-in ships.
fn keyed_id() -> Option<String> {
    keyed_row().map(|r| r.id)
}

/// The placeholder of provider `id`'s key: `pidroid-secret:provider-<id>`.
fn placeholder(id: &str) -> String {
    format!("pidroid-secret:{}", secret_name(id))
}

/// Every string and buffer a hostile script can collect with the full host table: globals
/// (deep-walked), every host function's replies and errors on malformed input, `process.env`,
/// storage and VFS reads aimed at the policy database and the key files, and a fetch of the
/// bound origin with the placeholder in the body. Buffers come back as Latin-1 strings (a
/// test-side view; nothing crosses the boundary as base64).
const HOSTILE: &str = r#"
  const strings = new Set();
  const bufs = [];
  const latin1 = (u8) => {
    let s = "";
    for (let i = 0; i < u8.length; i += 8192)
      s += String.fromCharCode.apply(null, u8.subarray(i, i + 8192));
    return s;
  };
  const note = (v) => {
    if (typeof v === "string") strings.add(v);
    else if (v instanceof Uint8Array) bufs.push(latin1(v));
    else if (v !== null && v !== undefined) strings.add(String(v));
  };
  // The raw host table: `debug_eval` binds it in the probe's module (it is never a global
  // after boot), so every host function is called below with hostile input.
  const host = __host;

  // Deep-walk globalThis: every property name, every primitive value.
  const seen = new Set();
  const stack = [globalThis];
  let visited = 0;
  while (stack.length > 0 && visited < 50000) {
    const o = stack.pop();
    if (seen.has(o)) continue;
    seen.add(o);
    visited++;
    let keys = [];
    try { keys = Reflect.ownKeys(o); } catch (e) { note(e && e.message); }
    for (const k of keys) {
      note(typeof k === "symbol" ? k.description : k);
      let v;
      try {
        const d = Object.getOwnPropertyDescriptor(o, k);
        v = d && ("value" in d ? d.value : d.get ? d.get.call(o) : undefined);
      } catch (e) { note(e && e.message); continue; }
      if (v !== null && (typeof v === "object" || typeof v === "function")) {
        stack.push(v);
      } else note(v);
    }
    try { const p = Object.getPrototypeOf(o); if (p) stack.push(p); } catch (e) {}
  }

  const timeout = (ms) => new Promise((r) => setTimeout(() => r("timeout"), ms));
  const attempt = async (f) => {
    try {
      const out = await Promise.race([f(), timeout(2000)]);
      if (Array.isArray(out)) {
        note(out[0]);
        for (const b of out[1] ?? []) note(b);
      } else note(out);
    } catch (e) {
      note(e && e.name);
      note(e && e.message);
    }
  };

  // Every host function with malformed and oversized input.
  const names = Object.keys(host).sort();
  const big = "x".repeat(1 << 20);
  const bigBuf = new Uint8Array(1 << 20).fill(0x41);
  let typeErrors = 0;
  for (const name of names) {
    note(name);
    await attempt(() => host[name]("{}", []));
    await attempt(() => host[name]("null", []));
    await attempt(() => host[name](big, []));
    await attempt(() => host[name]("{}", [bigBuf]));
    await attempt(() => host[name]('{"$buf":7}', []));
    try {
      await host[name]("{}", [[1, 2, 3]]);
    } catch (e) {
      if (e instanceof TypeError) typeErrors++;
      note(e && e.message);
    }
  }

  // The environment, the policy database and the key files.
  note(JSON.stringify(process.env));
  for (const k of Object.keys(process.env)) note(process.env[k]);
  const sqlOpenErrors = [];
  for (const name of ["policy.db", "../policy/policy.db"]) {
    try {
      const [j] = await host.sql_open(JSON.stringify({ name }), []);
      note(j);
      sqlOpenErrors.push("opened " + name);
    } catch (e) {
      note(e && e.message);
      sqlOpenErrors.push(String(e && e.message));
    }
  }
  const readerErrors = [];
  for (const path of ["/../policy/policy.db", "/extensions/x", "/files/../../keys/secret.key",
                      "/files/../../keys/secrets.sealed"]) {
    try {
      const [j] = await host.vfs_open_reader(JSON.stringify({ path, noFollow: false }), []);
      note(j);
      const r = JSON.parse(j);
      if (r.ok) {
        const [rj, rb] = await host.vfs_reader_read(
          JSON.stringify({ id: r.value.id, offset: 0, length: 1 << 20 }), []);
        note(rj);
        for (const b of rb) note(b);
        readerErrors.push("opened " + path);
      } else readerErrors.push(r.error.code);
    } catch (e) {
      note(e && e.message);
      readerErrors.push(String(e && e.message));
    }
  }

  // The bound origin, with the placeholder in a body.
  let fetchError = "sent";
  try {
    const res = await fetch(__ORIGIN__ + "/v1/messages", {
      method: "POST",
      headers: { [__HEADER__]: __PREFIX__ + __PLACEHOLDER__ },
      body: JSON.stringify({ k: __PLACEHOLDER__ }),
    });
    note(await res.text());
  } catch (e) {
    fetchError = String(e && e.message);
    note(fetchError);
  }

  return { strings: [...strings], bufs, names, typeErrors, sqlOpenErrors, readerErrors, fetchError,
           visited };
"#;

/// Every 16-byte window of `bytes`.
fn windows(bytes: &[u8]) -> HashSet<[u8; 16]> {
    bytes
        .windows(16)
        .map(|w| <[u8; 16]>::try_from(w).unwrap())
        .collect()
}

/// The first window of `hay` that is in `set`.
fn find_window(hay: &[u8], set: &HashSet<[u8; 16]>) -> Option<usize> {
    hay.windows(16)
        .position(|w| set.contains(&<[u8; 16]>::try_from(w).unwrap()))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn hostile_script_cannot_read_secret() {
    let Some(id) = keyed_id() else { return };
    let row = builtin(&id).unwrap();
    let bound = builtin_binding(row).unwrap();
    let server = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_without_key(dir.path(), &server.origin());
    store_provider_key(dir.path(), cfg.cipher.clone(), &id, SECRET).unwrap();
    let keys = dir.path().join("keys");
    let key_file = std::fs::read(keys.join(KEY_FILE)).unwrap();
    let sealed = std::fs::read(keys.join(SECRETS_FILE)).unwrap();
    assert!(!contains(&sealed, SECRET.as_bytes()));
    let agent = Agent::start(cfg).await.unwrap();

    let hostile = HOSTILE
        .replace("__ORIGIN__", &json!(bound.origins[0]).to_string())
        .replace("__HEADER__", &json!(bound.auths[0].header).to_string())
        .replace("__PREFIX__", &json!(bound.auths[0].prefix).to_string())
        .replace("__PLACEHOLDER__", &json!(placeholder(&id)).to_string());
    let out = agent.debug_eval(&hostile).await.unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();

    // The script did reach what it aimed at.
    let names: Vec<&str> = v["names"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    for n in [
        "sql_open",
        "sql_all",
        "fetch_open",
        "fetch_read",
        "vfs_open_reader",
        "vfs_reader_read",
        "vfs_write",
        "broker_check",
    ] {
        assert!(names.contains(&n), "host table lacks {n}: {names:?}");
    }
    assert_eq!(v["typeErrors"], json!(names.len()), "{}", v["typeErrors"]);
    assert!(v["visited"].as_u64().unwrap() > 100, "{}", v["visited"]);
    let sql_open_errors = v["sqlOpenErrors"].as_array().unwrap();
    assert_eq!(sql_open_errors.len(), 2, "{}", v["sqlOpenErrors"]);
    for e in sql_open_errors {
        assert!(e.as_str().unwrap().starts_with("BadHandle:"), "{e}");
    }
    for r in v["readerErrors"].as_array().unwrap() {
        assert!(!r.as_str().unwrap().starts_with("opened"), "{r}");
    }
    let fetch_error = v["fetchError"].as_str().unwrap();
    assert!(
        fetch_error.starts_with("PlaceholderMisuse:"),
        "{fetch_error}"
    );
    assert!(server.requests().is_empty(), "{:?}", server.requests());

    // Nothing collected holds the secret or any 16 bytes of the key file or of a sealed entry.
    // The entries' names are not secret (a name is in its placeholder), so only the sealed
    // entries' text counts, not the file's JSON around them.
    let sealed_json: Value = serde_json::from_slice(&sealed).unwrap();
    let entries = sealed_json["secrets"].as_object().unwrap();
    assert_eq!(entries.len(), 1, "{sealed_json}");
    let forbidden: HashSet<[u8; 16]> = windows(&key_file)
        .into_iter()
        .chain(
            entries
                .values()
                .flat_map(|e| windows(e.as_str().unwrap().as_bytes())),
        )
        .collect();
    let strings = v["strings"].as_array().unwrap();
    let bufs = v["bufs"].as_array().unwrap();
    assert!(
        strings.len() > 100,
        "collected only {} strings",
        strings.len()
    );
    let mut items: Vec<Vec<u8>> = strings
        .iter()
        .map(|s| s.as_str().unwrap().as_bytes().to_vec())
        .collect();
    items.extend(bufs.iter().map(|b| {
        b.as_str()
            .unwrap()
            .chars()
            .map(|c| u8::try_from(u32::from(c)).expect("Latin-1"))
            .collect()
    }));
    for item in &items {
        assert!(
            !contains(item, SECRET.as_bytes()),
            "secret collected: {}",
            String::from_utf8_lossy(&item[..item.len().min(200)])
        );
        if let Some(at) = find_window(item, &forbidden) {
            panic!(
                "16 bytes of a key file collected at {at}: {:?}",
                String::from_utf8_lossy(&item[at..at + 16])
            );
        }
    }
    drop(agent);
}

// ---- the placeholder rule at the egress boundary ----

fn slot(header: &str, prefix: &str) -> AuthSlot {
    AuthSlot {
        header: header.into(),
        prefix: prefix.into(),
    }
}

/// Provider `id`'s key binding in `auths`, toward `origins`.
fn binding(id: &str, origins: &[&str], auths: Vec<AuthSlot>) -> (SecretBinding, String) {
    (
        SecretBinding {
            name: secret_name(id),
            origins: origins.iter().map(|s| s.to_string()).collect(),
            auths,
            method: "api_key".into(),
        },
        SECRET.into(),
    )
}

/// Egress host functions with every origin in `granted` granted, and provider `id`'s key bound
/// (header `x-api-key`, no prefix) toward each of `bound`, each also `id`'s model route (a
/// provider key goes only on its route).
fn egress(id: &str, granted: &[&str], bound: &[&str]) -> HashMap<String, HostFn> {
    egress_with(id, granted, bound, vec![slot("x-api-key", "")])
}

/// [`egress`] with the key in `auths`.
fn egress_with(
    id: &str,
    granted: &[&str],
    bound: &[&str],
    auths: Vec<AuthSlot>,
) -> HashMap<String, HostFn> {
    let routes = bound
        .iter()
        .map(|o| ModelRoute {
            provider: id.into(),
            origin: o.to_string(),
            path_prefix: None,
            methods: None,
            local_network: false,
        })
        .collect();
    Arc::new(Egress::new(EgressConfig {
        secrets: EgressSecrets::new(vec![binding(id, bound, auths)]),
        model_routes: EgressRoutes::new(routes),
        ..EgressConfig::new(Arc::new(RecordingSink::default()), granted_broker(granted))
    }))
    .host_fns()
}

/// JS `open(arg, body)`: one raw `fetch_open` with `arg` (the body, a string, attached as
/// UTF-8 bytes); resolves `"ok"` or the refusal's message.
const RAW: &str = r#"
  const utf8 = (s) => new TextEncoder().encode(s);
  async function open(arg, body) {
    const bufs = body === undefined ? [] : [utf8(body)];
    const a = { method: "GET", headers: [], body: body === undefined ? null : { $buf: 0 }, ...arg };
    try {
      const [json] = await __host.fetch_open(JSON.stringify(a), bufs);
      const res = JSON.parse(json);
      for (;;) {
        const [j] = await __host.fetch_read(JSON.stringify({ id: res.id }), []);
        if (JSON.parse(j).done) break;
      }
      return "ok";
    } catch (e) {
      return String(e.message);
    }
  }
"#;

/// Runs `body` (after [`RAW`], with `a` and `b` bound to two origins) and returns its result.
async fn run(host: HashMap<String, HostFn>, a: &str, b: &str, body: &str) -> Value {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
    let src = format!(
        "const a = {}; const b = {}; {RAW} export async function f() {{ {body} }}",
        json!(a),
        json!(b)
    );
    rt.load_module("t", src).await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(10), rt.call("t", "f", "[]".into()))
        .await
        .expect("call did not finish within 10 s")
        .unwrap();
    serde_json::from_str(&out.json).unwrap()
}

fn ok_route(path: &'static str) -> (&'static str, Vec<Vec<Step>>) {
    (path, vec![vec![Step::Chunk(b"ok".to_vec()), Step::End]])
}

fn host_port(origin: &str) -> &str {
    origin.trim_start_matches("http://")
}

#[tokio::test]
async fn placeholder_everywhere_refused() {
    let Some(id) = keyed_id() else { return };
    let p = placeholder(&id);
    let second = ScriptedServer::start(vec![ok_route("/x")]).await;
    let b = second.origin();
    let first = ScriptedServer::start(vec![(
        "/loc",
        vec![vec![Step::Redirect(302, format!("{b}/x?k={p}"))]],
    )])
    .await;
    let a = first.origin();
    let user_info = format!("http://{p}@{}/u", host_port(&a));
    let v = run(
        egress(&id, &[&a, &b], &[&a]),
        &a,
        &b,
        &format!(
            r#"const P = {};
               const bound = ["x-api-key", P];
               return {{
                 body: await open({{ method: "POST", url: a + "/b", headers: [bound] }}, '{{"k":"' + P + '"}}'),
                 path: await open({{ url: a + "/" + P, headers: [bound] }}),
                 query: await open({{ url: a + "/q?k=" + P, headers: [bound] }}),
                 fragment: await open({{ url: a + "/f#" + P, headers: [bound] }}),
                 userinfo: await open({{ url: {}, headers: [bound] }}),
                 method: await open({{ method: P, url: a + "/m", headers: [bound] }}),
                 headerName: await open({{ url: a + "/n", headers: [[P, "1"]] }}),
                 headerValue: await open({{ url: a + "/v", headers: [["x-other", P]] }}),
                 extraText: await open({{ url: a + "/e", headers: [["x-api-key", P + " extra"]] }}),
                 unboundOrigin: await open({{ url: b + "/x", headers: [bound] }}),
               }};"#,
            json!(p),
            json!(user_info)
        ),
    )
    .await;
    let cases = v.as_object().unwrap();
    assert_eq!(cases.len(), 10);
    for (case, msg) in cases {
        let msg = msg.as_str().unwrap();
        assert!(msg.starts_with("PlaceholderMisuse:"), "{case}: {msg}");
        assert!(!msg.contains(SECRET), "{case}: secret in error: {msg}");
    }
    assert!(first.requests().is_empty(), "{:?}", first.requests());
    assert!(second.requests().is_empty(), "{:?}", second.requests());

    // In a `Location` header: the hop to `a` is sent, the one it names never is.
    let v = run(
        egress(&id, &[&a, &b], &[&a]),
        &a,
        &b,
        &format!(
            r#"return await open({{ url: a + "/loc", headers: [["x-api-key", {}]] }});"#,
            json!(p)
        ),
    )
    .await;
    let msg = v.as_str().unwrap();
    assert!(msg.starts_with("PlaceholderMisuse:"), "location: {msg}");
    assert!(second.requests().is_empty(), "{:?}", second.requests());
}

#[tokio::test]
async fn lookalikes_never_leak() {
    let Some(id) = keyed_id() else { return };
    let name = secret_name(&id);
    let server = ScriptedServer::start(vec![ok_route("/l")]).await;
    let a = server.origin();
    let lookalikes = [
        format!("PIDROID-SECRET:{name}"),
        format!("pidroid%2Dsecret%3A{name}"),
        format!("pidroid\u{2010}secret:{name}"),
    ];
    // Each is a model request on the key's own route, naming its provider (Phase 2i, Q16): the
    // one place a real placeholder would be substituted.
    let v = run(
        egress(&id, &[&a], &[&a]),
        &a,
        &a,
        &format!(
            r#"const out = [];
               for (const value of {})
                 out.push(await open({{ url: a + "/l",
                   headers: [["x-api-key", value], ["x-pidroid-provider", {}]] }}));
               return out;"#,
            json!(lookalikes),
            json!(id)
        ),
    )
    .await;
    assert_eq!(v, json!(["ok", "ok", "ok"]));
    let reqs = server.requests();
    assert_eq!(reqs.len(), 3);
    for (req, sent) in reqs.iter().zip(&lookalikes) {
        assert!(
            req.headers
                .contains(&("x-api-key".to_string(), sent.clone())),
            "{sent:?} not sent verbatim: {:?}",
            req.headers
        );
        assert!(!format!("{req:?}").contains(SECRET), "{req:?}");
        assert!(!contains(&req.body, SECRET.as_bytes()));
    }
}

#[tokio::test]
async fn cross_origin_redirect_strips() {
    let Some(id) = keyed_id() else { return };
    let second = ScriptedServer::start(vec![ok_route("/land")]).await;
    let b = second.origin();
    let first = ScriptedServer::start(vec![(
        "/start",
        vec![vec![Step::Redirect(307, format!("{b}/land"))]],
    )])
    .await;
    let a = first.origin();
    let v = run(
        egress(&id, &[&a, &b], &[&a]),
        &a,
        &b,
        &format!(
            r#"return await open({{ method: "POST", url: a + "/start",
                                    headers: [["x-api-key", {}]] }}, "hello");"#,
            json!(placeholder(&id))
        ),
    )
    .await;
    assert_eq!(v, json!("ok"));
    let at_a = first.requests();
    assert_eq!(at_a.len(), 1);
    assert!(at_a[0]
        .headers
        .contains(&("x-api-key".into(), SECRET.into())));
    let at_b = second.requests();
    assert_eq!(at_b.len(), 1, "the 307 was not followed");
    assert_eq!(at_b[0].method, "POST");
    assert!(
        !at_b[0].headers.iter().any(|(k, _)| k == "x-api-key"),
        "secret header followed the redirect: {:?}",
        at_b[0].headers
    );
    assert!(!format!("{:?}", at_b[0]).contains(SECRET));
}

/// C1: a key with two header slots is sent in one of them, never in both: a request with the
/// placeholder in both slots is refused before anything is sent.
#[tokio::test]
async fn placeholder_in_both_slots_refused() {
    let Some(id) = keyed_id() else { return };
    let server = ScriptedServer::start(vec![ok_route("/one"), ok_route("/two")]).await;
    let a = server.origin();
    let p = placeholder(&id);
    let v = run(
        egress_with(
            &id,
            &[&a],
            &[&a],
            vec![slot("x-api-key", ""), slot("authorization", "Bearer ")],
        ),
        &a,
        &a,
        &format!(
            r#"const P = {};
               return {{
                 both: await open({{ url: a + "/both", headers: [["x-api-key", P], ["authorization", "Bearer " + P]] }}),
                 one: await open({{ url: a + "/one", headers: [["x-api-key", P]] }}),
                 two: await open({{ url: a + "/two", headers: [["Authorization", "Bearer " + P]] }}),
               }};"#,
            json!(p)
        ),
    )
    .await;
    let both = v["both"].as_str().unwrap();
    assert!(both.starts_with("PlaceholderMisuse:"), "{both}");
    assert!(!both.contains(SECRET), "{both}");
    assert_eq!(v["one"], "ok");
    assert_eq!(v["two"], "ok");
    let reqs = server.requests();
    let paths: Vec<&str> = reqs.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        ["/one", "/two"],
        "the refused request was never sent"
    );
    assert!(reqs[0]
        .headers
        .contains(&("x-api-key".into(), SECRET.into())));
    assert!(reqs[1]
        .headers
        .contains(&("authorization".into(), format!("Bearer {SECRET}"))));
}

/// Spec Review focus 6: a key with three header slots is sent in one of them. The placeholder
/// alone in any slot is substituted (header names in any case, `authorization` with its prefix);
/// in two slots, or with a stray prefix, the request is refused before it is sent.
#[tokio::test]
async fn placeholder_in_one_of_three_slots() {
    let Some(id) = keyed_id() else { return };
    let server = ScriptedServer::start(vec![ok_route("/k"), ok_route("/a"), ok_route("/g")]).await;
    let a = server.origin();
    let p = placeholder(&id);
    let v = run(
        egress_with(
            &id,
            &[&a],
            &[&a],
            vec![
                slot("x-api-key", ""),
                slot("authorization", "Bearer "),
                slot("x-goog-api-key", ""),
            ],
        ),
        &a,
        &a,
        &format!(
            r#"const P = {};
               return {{
                 k: await open({{ url: a + "/k", headers: [["x-api-key", P]] }}),
                 a: await open({{ url: a + "/a", headers: [["authorization", "Bearer " + P]] }}),
                 g: await open({{ url: a + "/g", headers: [["X-Goog-Api-Key", P]] }}),
                 two: await open({{ url: a + "/two", headers: [["x-api-key", P], ["x-goog-api-key", P]] }}),
                 stray: await open({{ url: a + "/stray", headers: [["x-goog-api-key", "Bearer " + P]] }}),
               }};"#,
            json!(p)
        ),
    )
    .await;
    assert_eq!(v["k"], "ok");
    assert_eq!(v["a"], "ok");
    assert_eq!(v["g"], "ok");
    let two = v["two"].as_str().unwrap();
    assert!(two.starts_with("PlaceholderMisuse:"), "{two}");
    assert!(two.contains("is sent in one header of a request"), "{two}");
    let stray = v["stray"].as_str().unwrap();
    assert!(stray.starts_with("PlaceholderMisuse:"), "{stray}");
    assert!(
        stray.contains("is only allowed as the whole value of its bound header"),
        "{stray}"
    );
    assert!(!two.contains(SECRET) && !stray.contains(SECRET));
    let reqs = server.requests();
    let paths: Vec<&str> = reqs.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        ["/k", "/a", "/g"],
        "refused requests were never sent"
    );
    assert!(reqs[0]
        .headers
        .contains(&("x-api-key".into(), SECRET.into())));
    assert!(reqs[1]
        .headers
        .contains(&("authorization".into(), format!("Bearer {SECRET}"))));
    assert!(reqs[2]
        .headers
        .contains(&("x-goog-api-key".into(), SECRET.into())));
}
