//! Web API globals installed by `install_shims` before any module loads.

use std::collections::HashMap;
use std::time::Duration;

use futures::FutureExt;
use pidroid_core::runtime::{HostFn, Message, RuntimeError, RuntimeHandle, RuntimeLimits};
use serde_json::{json, Value};

const BUNDLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime-js/dist/agent.mjs"
);

/// Runs `body` as the body of an async function in a fresh runtime and returns its JSON result.
async fn run(body: &str) -> Value {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    run_in(&rt, body).await
}

async fn run_in(rt: &RuntimeHandle, body: &str) -> Value {
    let name = format!("m{}", body.len());
    rt.load_module(&name, format!("export async function f(){{ {body} }}"))
        .await
        .unwrap();
    let out = tokio::time::timeout(Duration::from_secs(5), rt.call(&name, "f", "[]".into()))
        .await
        .expect("call did not finish within 5 s")
        .unwrap();
    serde_json::from_str(&out.json).unwrap()
}

// ---- timers ----

#[tokio::test]
async fn set_timeout_resolves_after_delay() {
    let v = run(r#"const t0 = Date.now();
                   await new Promise(r => setTimeout(r, 20));
                   return Date.now() - t0;"#)
    .await;
    let ms = v.as_f64().unwrap();
    assert!((18.0..500.0).contains(&ms), "setTimeout(20) took {ms} ms");
}

#[tokio::test]
async fn clear_timeout_cancels() {
    let v = run(r#"let fired = false;
                   const id = setTimeout(() => { fired = true }, 20);
                   clearTimeout(id);
                   await new Promise(r => setTimeout(r, 60));
                   return fired;"#)
    .await;
    assert_eq!(v, json!(false));
}

#[tokio::test]
async fn set_interval_fires_repeatedly() {
    let v = run(r#"let n = 0;
                   const id = setInterval(() => { n++ }, 20);
                   await new Promise(r => setTimeout(r, 70));
                   clearInterval(id);
                   const seen = n;
                   await new Promise(r => setTimeout(r, 50));
                   return [seen, n];"#)
    .await;
    let seen = v[0].as_u64().unwrap();
    assert!(seen >= 2, "setInterval(20) fired {seen} times in 70 ms");
    assert_eq!(v[0], v[1], "interval kept firing after clearInterval");
}

#[tokio::test]
async fn timer_after_long_idle_does_not_poison() {
    // The idle wait (400 ms) is far longer than the 100 ms slice; the callback does enough
    // work for QuickJS to consult the interrupt handler. Without a slice reset when the timer
    // fires, the watchdog would trip and poison the runtime.
    let limits = RuntimeLimits {
        cpu_slice: Duration::from_millis(100),
        ..RuntimeLimits::default()
    };
    let rt = RuntimeHandle::spawn(limits, HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function arm(){
             setTimeout(() => {
               let x = 0;
               for (let i = 0; i < 300000; i++) x += i;
               globalThis.result = x;
             }, 400);
             return null;
           }
           export function check(){ return globalThis.result ?? null }"#
            .into(),
    )
    .await
    .unwrap();
    rt.call("m", "arm", "[]".into()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let out = rt.call("m", "check", "[]".into()).await;
    assert_eq!(out, Ok("44999850000".into()));
}

#[tokio::test]
async fn timer_progresses_after_async_call_returns() {
    // `arm` awaits a short timer, so its own task is the last to poll rquickjs's scheduler.
    // The longer timer it leaves behind must still fire before the next call.
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export async function arm(){
             setTimeout(() => { globalThis.done = true }, 60);
             await new Promise(r => setTimeout(r, 10));
             return null;
           }
           export function check(){ return globalThis.done === true }"#
            .into(),
    )
    .await
    .unwrap();
    rt.call("m", "arm", "[]".into()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        rt.call("m", "check", "[]".into()).await.unwrap().json,
        "true"
    );
}

#[tokio::test]
async fn queue_microtask_runs_before_timeout_zero() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"globalThis.log = [];
           export function arm(){
             setTimeout(() => log.push("t"), 0);
             queueMicrotask(() => log.push("m"));
             return null;
           }
           export function check(){ return log }"#
            .into(),
    )
    .await
    .unwrap();
    rt.call("m", "arm", "[]".into()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        rt.call("m", "check", "[]".into()).await.unwrap().json,
        r#"["m","t"]"#
    );
}

#[tokio::test]
async fn microtasks_flushed_after_sync_call() {
    // A call that returns synchronously must not leave its microtasks queued.
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"globalThis.log = [];
           export function arm(){
             queueMicrotask(() => log.push("m"));
             (async () => { await null; log.push("a") })();
             return null;
           }
           export function check(){ return log }"#
            .into(),
    )
    .await
    .unwrap();
    rt.call("m", "arm", "[]".into()).await.unwrap();
    assert_eq!(
        rt.call("m", "check", "[]".into()).await.unwrap().json,
        r#"["m","a"]"#
    );
}

#[tokio::test]
async fn throwing_callbacks_do_not_break_the_runtime() {
    let v = run(r#"setTimeout(() => { throw new Error("timer boom") }, 0);
                   queueMicrotask(() => { throw new Error("micro boom") });
                   await new Promise(r => setTimeout(r, 20));
                   return "alive";"#)
    .await;
    assert_eq!(v, json!("alive"));
}

// ---- encoding ----

#[tokio::test]
async fn text_encoding_round_trips() {
    let v = run(r#"const s = "héllo 🙂";
                   const bytes = new TextEncoder().encode(s);
                   const d = new TextDecoder();
                   const a = d.decode(new Uint8Array([0xF0, 0x9F]), { stream: true });
                   const b = d.decode(new Uint8Array([0x99, 0x82]), { stream: true });
                   const c = d.decode();
                   return { back: new TextDecoder().decode(bytes), isU8: bytes instanceof Uint8Array,
                            len: bytes.length, a, b, c };"#)
    .await;
    assert_eq!(
        v,
        json!({"back": "héllo 🙂", "isU8": true, "len": 11, "a": "", "b": "🙂", "c": ""})
    );
}

#[tokio::test]
async fn text_decoder_refuses_fatal_mode() {
    let v = run(
        r#"try { new TextDecoder("utf-8", { fatal: true }); return "no-throw" }
                   catch (e) { return e.name }"#,
    )
    .await;
    assert_eq!(v, json!("NotSupportedError"));
}

#[tokio::test]
async fn base64_round_trips() {
    let v =
        run(r#"return { rt: atob(btoa("hi")), enc: btoa("hi"), bin: btoa("\xff\x00") };"#).await;
    assert_eq!(v, json!({"rt": "hi", "enc": "aGk=", "bin": "/wA="}));
}

// ---- URL ----

#[tokio::test]
async fn url_resolves_relative() {
    let v = run(r#"const u = new URL("../b?x=1#h", "https://a.example/p/q");
                   return { href: u.href, host: u.host, path: u.pathname, search: u.search,
                            hash: u.hash, origin: u.origin, x: u.searchParams.get("x"),
                            str: String(u) };"#)
    .await;
    assert_eq!(
        v,
        json!({"href": "https://a.example/b?x=1#h", "host": "a.example", "path": "/b",
               "search": "?x=1", "hash": "#h", "origin": "https://a.example",
               "x": "1", "str": "https://a.example/b?x=1#h"})
    );
}

#[tokio::test]
async fn url_invalid_throws_type_error() {
    let v = run(r#"try { new URL("not a url"); return "no-throw" }
                   catch (e) { return e instanceof TypeError }"#)
    .await;
    assert_eq!(v, json!(true));
}

#[tokio::test]
async fn url_search_params_round_trip() {
    let v = run(r#"const p = new URLSearchParams("a=1&b=x+y&c=%C3%A9");
                   p.append("d", "é &=");
                   const q = new URLSearchParams(p.toString());
                   const u = new URL("https://a.example/p");
                   u.searchParams.set("k", "v w");
                   return { s: p.toString(), entries: [...q], b: q.get("b"), href: u.href };"#)
    .await;
    assert_eq!(
        v,
        json!({"s": "a=1&b=x+y&c=%C3%A9&d=%C3%A9+%26%3D",
               "entries": [["a","1"],["b","x y"],["c","é"],["d","é &="]],
               "b": "x y", "href": "https://a.example/p?k=v+w"})
    );
}

// ---- abort ----

#[tokio::test]
async fn abort_listener_fires() {
    let v = run(r#"const c = new AbortController();
                   let seen = null;
                   c.signal.addEventListener("abort", e => { seen = e.type });
                   c.abort();
                   return { seen, aborted: c.signal.aborted, reason: c.signal.reason.name };"#)
    .await;
    assert_eq!(
        v,
        json!({"seen": "abort", "aborted": true, "reason": "AbortError"})
    );
}

#[tokio::test]
async fn abort_signal_timeout() {
    let v = run(r#"const s = AbortSignal.timeout(20);
                   await new Promise(r => s.addEventListener("abort", r));
                   return { aborted: s.aborted, name: s.reason.name,
                            isDom: s.reason instanceof DOMException };"#)
    .await;
    assert_eq!(
        v,
        json!({"aborted": true, "name": "TimeoutError", "isDom": true})
    );
}

#[tokio::test]
async fn abort_signal_any() {
    let v = run(r#"const a = new AbortController(), b = new AbortController();
                   const s = AbortSignal.any([a.signal, b.signal]);
                   const before = s.aborted;
                   b.abort("why");
                   return { before, after: s.aborted, reason: s.reason, aStill: a.signal.aborted };"#)
    .await;
    assert_eq!(
        v,
        json!({"before": false, "after": true, "reason": "why", "aStill": false})
    );
}

// ---- crypto ----

#[tokio::test]
async fn crypto_random_uuid() {
    let v = run(
        r#"const re = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
                   const a = crypto.randomUUID(), b = crypto.randomUUID();
                   return { ok: re.test(a) && re.test(b), distinct: a !== b };"#,
    )
    .await;
    assert_eq!(v, json!({"ok": true, "distinct": true}));
}

#[tokio::test]
async fn crypto_get_random_values() {
    let v = run(r#"const a = new Uint8Array(16);
                   const r = crypto.getRandomValues(a);
                   return { same: r === a, nonZero: a.some(x => x !== 0) };"#)
    .await;
    assert_eq!(v, json!({"same": true, "nonZero": true}));
}

#[tokio::test]
async fn crypto_subtle_digest_sha256() {
    let v = run(r#"const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode("abc"));
                   return { isBuf: d instanceof ArrayBuffer,
                            hex: [...new Uint8Array(d)].map(b => b.toString(16).padStart(2, "0")).join("") };"#)
    .await;
    assert_eq!(
        v,
        json!({"isBuf": true,
               "hex": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"})
    );
}

// ---- clone, misc ----

#[tokio::test]
async fn structured_clone_deep_copies() {
    let v = run(
        r#"const input = { a: [1, { b: 2 }], d: new Date(0), m: new Map([[1, 2]]),
                                   s: new Set(["x"]), u: new Uint8Array([1, 2]) };
                   const c = structuredClone(input);
                   return { same: c === input, sameA: c.a === input.a, a: c.a,
                            d: c.d instanceof Date && c.d.getTime(),
                            m: c.m instanceof Map && [...c.m], s: c.s instanceof Set && [...c.s],
                            u: c.u instanceof Uint8Array && c.u !== input.u && [...c.u] };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"same": false, "sameA": false, "a": [1, {"b": 2}], "d": 0,
               "m": [[1, 2]], "s": ["x"], "u": [1, 2]})
    );
}

#[tokio::test]
async fn console_performance_process() {
    let v = run(
        r#"console.log("hello", { a: 1 }); console.error(new Error("e"));
                   console.warn("w"); console.info("i"); console.debug("d");
                   const t = performance.now();
                   return { t: typeof t === "number" && t >= 0, env: typeof process.env };"#,
    )
    .await;
    assert_eq!(v, json!({"t": true, "env": "object"}));
}

#[tokio::test]
async fn form_data_is_inert() {
    let v = run(r#"let name = null;
                   try { new FormData(); } catch (e) { name = e.name; }
                   return { fn: typeof FormData, isInstance: ({}) instanceof FormData, name };"#)
    .await;
    assert_eq!(
        v,
        json!({"fn": "function", "isInstance": false, "name": "NotSupportedError"})
    );
}

// ---- discovery ----

#[tokio::test]
async fn bundle_boots_without_reference_errors() {
    let source = std::fs::read_to_string(BUNDLE).expect("runtime-js/dist/agent.mjs");
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    match rt.load_module("agent", source).await {
        Ok(()) => {}
        Err(RuntimeError::Js(msg)) if msg.contains("ReferenceError") => {
            panic!("bundle needs a missing global: {msg}")
        }
        Err(e) => panic!("bundle failed to load: {e:?}"),
    }
}

// ---- codec agreement (R5) ----

/// The module-side codec (`boundary.ts`, exported by `agent.mjs`) carries bytes as attached
/// buffers through the bridge: an echo host function sees each buffer, and decoding its reply
/// gives back the value, every byte view as a `Uint8Array`. No base64 codec is left.
#[tokio::test]
async fn buf_codecs_agree() {
    let source = std::fs::read_to_string(BUNDLE)
        .unwrap_or_else(|e| panic!("{BUNDLE}: {e}. Run `npm run build` in runtime-js first"));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
    let seen2 = seen.clone();
    let echo: HostFn = std::sync::Arc::new(move |m: Message| {
        *seen2.lock().unwrap() = m.bufs.clone();
        async move { Ok(m) }.boxed()
    });
    let host = HashMap::from([("echo".to_string(), echo)]);
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
    rt.load_module("agent", source).await.unwrap();
    let body = r#"
        import { boundaryEncode, boundaryDecode } from "agent";
        export async function f() {
          const u8 = new Uint8Array(256);
          for (let i = 0; i < 256; i++) u8[i] = i;
          const input = { a: u8, b: [new ArrayBuffer(3), u8.subarray(1, 3)], n: 2n ** 70n };
          const [json, bufs] = await __host.echo(...boundaryEncode(input));
          const out = boundaryDecode(json, bufs);
          const same = (x, want) => x instanceof Uint8Array && x.length === want.length && want.every((b, i) => x[i] === b);
          return {
            a: same(out.a, Array.from(u8)),
            b0: same(out.b[0], [0, 0, 0]),
            b1: same(out.b[1], [1, 2]),
            n: out.n === 2n ** 70n,
            keys: Object.keys(out).join(),
            noB64: typeof globalThis.__b64 === "undefined",
          };
        }"#;
    rt.load_module("t", body.to_string()).await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(60), rt.call("t", "f", "[]".into()))
        .await
        .expect("call did not finish within 60 s")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&out.json).unwrap(),
        json!({"a": true, "b0": true, "b1": true, "n": true, "keys": "a,b,n", "noB64": true})
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![(0..=255).collect::<Vec<u8>>(), vec![0, 0, 0], vec![1, 2]]
    );
}
