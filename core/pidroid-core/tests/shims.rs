//! Web API globals installed by `install_shims` before any module loads.

use std::collections::HashMap;
use std::time::Duration;

use futures::FutureExt;
use pidroid_core::runtime::{
    AgentChunks, HostFn, Message, ModuleCode, ModuleSource, NoModules, RuntimeError, RuntimeHandle,
    RuntimeLimits,
};
use serde_json::{json, Value};

/// Runs `body` as the body of an async function in a fresh runtime and returns its JSON result.
async fn run(body: &str) -> Value {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    run_in(&rt, body).await
}

async fn run_in(rt: &RuntimeHandle, body: &str) -> Value {
    run_for(rt, body, Duration::from_secs(5)).await
}

async fn run_for(rt: &RuntimeHandle, body: &str, most: Duration) -> Value {
    let name = format!("m{}", body.len());
    rt.load_module(&name, format!("export async function f(){{ {body} }}"))
        .await
        .unwrap();
    let out = tokio::time::timeout(most, rt.call(&name, "f", "[]".into()))
        .await
        .expect("call did not finish in time")
        .unwrap();
    serde_json::from_str(&out.json).unwrap()
}

// ---- EventTarget ----

#[tokio::test]
async fn many_listeners_on_one_signal_add_and_remove_within_a_slice() {
    let v = run(r#"const c = new AbortController();
                   const fs = Array.from({ length: 20000 }, () => () => {});
                   for (const f of fs) c.signal.addEventListener("abort", f);
                   for (let i = fs.length - 1; i >= 0; i--) c.signal.removeEventListener("abort", fs[i]);
                   return true;"#)
    .await;
    assert_eq!(v, json!(true));
}

#[tokio::test]
async fn listeners_keep_order_once_capture_and_removal_during_dispatch() {
    let v = run(r#"const t = new EventTarget(), seen = [];
                   const b = () => seen.push("b");
                   const c = () => seen.push("c");
                   const a = () => { seen.push("a"); t.removeEventListener("x", c); t.addEventListener("x", d); };
                   const d = () => seen.push("d");
                   t.addEventListener("x", a, { once: true });
                   t.addEventListener("x", b);
                   t.addEventListener("x", b);
                   t.addEventListener("x", b, true);
                   t.addEventListener("x", c);
                   t.dispatchEvent(new Event("x"));
                   seen.push("|");
                   t.removeEventListener("x", b, true);
                   t.addEventListener("x", a);
                   t.dispatchEvent(new Event("x"));
                   return seen.join("");"#)
    .await;
    assert_eq!(v, json!("abb|bda"));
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

#[tokio::test]
async fn url_search_params_form_edge_cases() {
    let v = run(
        r#"const p = new URLSearchParams("?a=%zz&b=%E9&c=%C3%A9%&d&=e&&f=1=2&+g+=h+%2B");
                   const q = new URLSearchParams();
                   q.append("!'()~*-._ \u{1F600}", "\uD800/?#[]@$,;:");
                   // A lone surrogate is decoded as U+FFFD (WHATWG: the input is UTF-8 encoded).
                   const r = new URLSearchParams("s=\uD800");
                   return { p: [...p], q: q.toString(), r: r.get("s") === "\uFFFD" };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"p": [["a", "%zz"], ["b", "\u{FFFD}"], ["c", "é%"], ["d", ""], ["", "e"],
                     ["f", "1=2"], [" g ", "h +"]],
               "q": "%21%27%28%29%7E*-._+%F0%9F%98%80=%EF%BF%BD%2F%3F%23%5B%5D%40%24%2C%3B%3A",
               "r": true})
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

#[tokio::test]
async fn crypto_subtle_digest_sha1() {
    let v = run(r#"const hex = async (d) => [...new Uint8Array(await crypto.subtle.digest(d, new TextEncoder().encode("abc")))]
                       .map(b => b.toString(16).padStart(2, "0")).join("");
                   return [await hex("SHA-1"), await hex({ name: "sha-1" })];"#)
    .await;
    let want = "a9993e364706816aba3e25717850c26c9cd0d89d";
    assert_eq!(v, json!([want, want]));
}

// ---- CompressionStream, DecompressionStream ----

/// JS helpers: `pipe(bytes, ts)` runs `bytes` through a transform stream in 3-byte chunks.
const STREAM_HELPERS: &str = r#"
    const pipe = async (bytes, ts) => {
        const w = ts.writable.getWriter();
        const done = (async () => { for (let i = 0; i < bytes.length; i += 3) await w.write(bytes.slice(i, i + 3)); await w.close(); })();
        const out = new Uint8Array(await new Response(ts.readable).arrayBuffer());
        await done;
        return out;
    };
    const hex = (u) => [...u].map(b => b.toString(16).padStart(2, "0")).join("");
"#;

#[tokio::test]
async fn compression_streams_round_trip() {
    let body = format!(
        r#"{STREAM_HELPERS}
        const text = "hello hello hello hello ".repeat(500);
        const input = new TextEncoder().encode(text);
        const res = {{}};
        for (const fmt of ["deflate", "deflate-raw", "gzip"]) {{
            const packed = await pipe(input, new CompressionStream(fmt));
            const back = await pipe(packed, new DecompressionStream(fmt));
            res[fmt] = {{ smaller: packed.length < input.length / 4, same: new TextDecoder().decode(back) === text,
                         head: fmt === "deflate-raw" ? "" : hex(packed.slice(0, 2)) }};
        }}
        return res;"#
    );
    let v = run(&body).await;
    assert_eq!(
        v,
        json!({
            "deflate": {"smaller": true, "same": true, "head": "789c"},
            "deflate-raw": {"smaller": true, "same": true, "head": ""},
            "gzip": {"smaller": true, "same": true, "head": "1f8b"},
        })
    );
}

#[tokio::test]
async fn decompression_stream_known_zlib_vector() {
    // zlib.compress(b"hello") at the default level.
    let body = format!(
        r#"{STREAM_HELPERS}
        const z = Uint8Array.from([0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x06, 0x2c, 0x02, 0x15]);
        return new TextDecoder().decode(await pipe(z, new DecompressionStream("deflate")));"#
    );
    assert_eq!(run(&body).await, json!("hello"));
}

#[tokio::test]
async fn decompression_stream_corrupt_input_errors() {
    let body = format!(
        r#"{STREAM_HELPERS}
        const bad = async (bytes) => {{
            try {{ await pipe(bytes, new DecompressionStream("deflate")); return "ok"; }}
            catch (e) {{ return e.name; }}
        }};
        const z = Uint8Array.from([0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x06, 0x2c, 0x02, 0x15]);
        return [await bad(new Uint8Array([1, 2, 3, 4, 5])), await bad(z.slice(0, 8))];"#
    );
    assert_eq!(run(&body).await, json!(["TypeError", "TypeError"]));
}

#[tokio::test]
async fn compression_stream_unknown_format_throws_type_error() {
    let v = run(r#"const name = (f) => { try { f(); return "ok"; } catch (e) { return e.name; } };
                   return [name(() => new CompressionStream("brotli")), name(() => new DecompressionStream("zstd")),
                           name(() => new CompressionStream())];"#)
    .await;
    assert_eq!(v, json!(["TypeError", "TypeError", "TypeError"]));
}

#[tokio::test]
async fn pipe_through_a_compression_stream_and_empty_input() {
    let v = run(r#"const src = new ReadableStream({ start(c) { c.enqueue(new TextEncoder().encode("abc")); c.close(); } });
                   const z = new Uint8Array(await new Response(src.pipeThrough(new CompressionStream("gzip"))).arrayBuffer());
                   const empty = new CompressionStream("deflate");
                   empty.writable.getWriter().close();
                   const e = new Uint8Array(await new Response(empty.readable).arrayBuffer());
                   return { gz: z.length > 10 && z[0] === 0x1f, emptyDeflate: e.length > 0 };"#)
    .await;
    assert_eq!(v, json!({"gz": true, "emptyDeflate": true}));
}

#[tokio::test]
async fn decompression_stream_refuses_a_bomb() {
    // 20 MiB of zeros packs to a few KB and unpacks past the per-call output limit.
    let body = format!(
        r#"{STREAM_HELPERS}
        const whole = async (bytes, ts) => {{
            const w = ts.writable.getWriter();
            const done = w.write(bytes).then(() => w.close());
            const out = new Uint8Array(await new Response(ts.readable).arrayBuffer());
            await done;
            return out;
        }};
        const packed = await whole(new Uint8Array(20 * 1024 * 1024), new CompressionStream("deflate"));
        let name = "ok";
        try {{ await whole(packed, new DecompressionStream("deflate")); }} catch (e) {{ name = e.name; }}
        // The runtime still works and the failed stream freed its slot.
        const again = await pipe(new TextEncoder().encode("hi"), new CompressionStream("gzip"));
        return {{ small: packed.length < 100000, name, again: again.length > 0 }};"#
    );
    assert_eq!(
        run(&body).await,
        json!({"small": true, "name": "TypeError", "again": true})
    );
}

#[tokio::test]
async fn a_compression_stream_has_no_total_limit() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    let body = r#"const mb = new Uint8Array(1 << 20);
                   for (let i = 0; i < mb.length; i += 65536) crypto.getRandomValues(mb.subarray(i, i + 65536));
                   const cs = new CompressionStream("deflate");
                   const w = cs.writable.getWriter(), r = cs.readable.getReader();
                   const fed = (async () => { for (let i = 0; i < 66; i++) { await w.write(mb); await new Promise(r => setTimeout(r, 0)); } await w.close(); })();
                   let n = 0;
                   for (let c; !(c = await r.read()).done;) n += c.value.length;
                   await fed;
                   return n > 64 * 1024 * 1024;"#;
    // Deflating takes a few seconds in an unoptimised build.
    let v = run_for(&rt, body, Duration::from_secs(60)).await;
    assert_eq!(v, json!(true));
}

#[tokio::test]
async fn a_decompression_stream_stops_at_its_total_limit() {
    let v = run(r#"const pack = async () => {
                       const cs = new CompressionStream("deflate");
                       const w = cs.writable.getWriter(), r = cs.readable.getReader();
                       const fed = (async () => { for (let i = 0; i < 80; i++) await w.write(new Uint8Array(1 << 20)); await w.close(); })();
                       const parts = [];
                       for (let c; !(c = await r.read()).done;) parts.push(c.value);
                       await fed;
                       return parts.flatMap(p => [...p]);
                   };
                   const packed = await pack();
                   const ds = new DecompressionStream("deflate");
                   const w = ds.writable.getWriter(), r = ds.readable.getReader();
                   const fed = (async () => { for (let i = 0; i < packed.length; i += 1000) await w.write(new Uint8Array(packed.slice(i, i + 1000))); await w.close(); })().catch(() => {});
                   let n = 0, name = "ok";
                   try { for (let c; !(c = await r.read()).done;) n += c.value.length; } catch (e) { name = e.name; }
                   await fed;
                   return [n <= 64 * 1024 * 1024, name];"#)
    .await;
    assert_eq!(v, json!([true, "TypeError"]));
}

#[tokio::test]
async fn compression_stream_slots_are_capped_and_freed() {
    // A pending read lifts the readable side's backpressure, so the write reaches the codec.
    let v = run(r#"const open = async (fmt = "deflate") => {
                       const cs = new CompressionStream(fmt);
                       const r = cs.readable.getReader();
                       r.read().catch(() => {});
                       const w = cs.writable.getWriter();
                       await w.write(new Uint8Array([1, 2, 3]));
                       return { cs, r, w };
                   };
                   const err = async (f) => { try { await f(); return "ok"; } catch (e) { return e.name; } };
                   const held = [];
                   for (let i = 0; i < 64; i++) held.push(await open());
                   const full = await err(() => open());
                   // An unused stream takes no slot.
                   const unused = new CompressionStream("gzip");
                   const stillFull = await err(() => open());
                   // Closing frees a slot.
                   const a = held.pop();
                   await a.w.close();
                   const afterClose = await err(() => open().then((h) => held.push(h)));
                   // Cancelling the readable side frees a slot.
                   const b = held.pop();
                   await b.r.cancel("done");
                   const afterCancel = await err(() => open().then((h) => held.push(h)));
                   // Aborting the writable side frees a slot.
                   const c = held.pop();
                   await c.w.abort("stop");
                   const afterAbort = await err(() => open().then((h) => held.push(h)));
                   return { full, stillFull, afterClose, afterCancel, afterAbort, unused: unused instanceof CompressionStream };"#)
    .await;
    assert_eq!(
        v,
        json!({"full": "TypeError", "stillFull": "TypeError", "afterClose": "ok", "afterCancel": "ok",
               "afterAbort": "ok", "unused": true})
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
async fn structured_clone_keeps_cycles_and_shared_refs() {
    let v = run(r#"const shared = { n: 1 };
                   const input = { x: shared, y: [shared], m: new Map([[shared, shared]]) };
                   input.self = input;
                   const buf = new ArrayBuffer(8);
                   input.v1 = new Uint8Array(buf, 2, 4);
                   input.v2 = new DataView(buf);
                   const c = structuredClone(input);
                   const [[mk, mv]] = [...c.m];
                   return { cycle: c.self === c, shared: c.x === c.y[0] && c.x === mk && mk === mv,
                            fresh: c.x !== shared, oneBuffer: c.v1.buffer === c.v2.buffer,
                            newBuffer: c.v1.buffer !== buf, offset: c.v1.byteOffset,
                            len: c.v1.length };"#)
    .await;
    assert_eq!(
        v,
        json!({"cycle": true, "shared": true, "fresh": true, "oneBuffer": true,
               "newBuffer": true, "offset": 2, "len": 4})
    );
}

#[tokio::test]
async fn structured_clone_values_and_errors() {
    let v = run(
        r#"const c = structuredClone({ u: undefined, z: -0, nan: NaN, inf: -Infinity, big: 2n ** 70n,
                                      re: /a+/gi, e: new RangeError("r"), arr: [1, , 3], arrU: [undefined],
                                      num: new Number(4) });
                   const code = (f) => { try { f(); return "ok"; } catch (e) { return `${e.name}:${e.code}`; } };
                   return { hasU: "u" in c && c.u === undefined, z: Object.is(c.z, -0),
                            nan: Number.isNaN(c.nan), inf: c.inf === -Infinity,
                            big: c.big === 2n ** 70n, re: c.re instanceof RegExp && String(c.re),
                            e: c.e instanceof RangeError && c.e.message, arr: c.arr.length,
                            hole: !(1 in c.arr), arrU: 0 in c.arrU, num: c.num,
                            fn: code(() => structuredClone({ f() {} })),
                            sym: code(() => structuredClone(Symbol("s"))),
                            getter: code(() => structuredClone({ get g() { throw new Error("x"); } })) };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"hasU": true, "z": true, "nan": true, "inf": true, "big": true, "re": "/a+/gi",
               "e": "r", "arr": 3, "hole": true, "arrU": true, "num": 4,
               "fn": "DataCloneError:25", "sym": "DataCloneError:25",
               "getter": "DataCloneError:25"})
    );
}

#[tokio::test]
async fn structured_clone_own_proto_key_and_uncloneables() {
    let v = run(
        r#"const c = structuredClone(JSON.parse('{"__proto__": {"admin": true}, "p": {"__proto__": 1}}'));
                   const code = (x) => { try { structuredClone(x); return "ok"; } catch (e) { return `${e.name}:${e.code}`; } };
                   return { admin: c.admin === undefined, plain: Object.getPrototypeOf(c) === Object.prototype,
                            own: Object.hasOwn(c, "__proto__") && c.__proto__ !== Object.prototype
                                 && Object.getOwnPropertyDescriptor(c, "__proto__").value.admin,
                            prim: Object.getOwnPropertyDescriptor(c.p, "__proto__")?.value,
                            weakMap: code(new WeakMap()), weakSet: code(new WeakSet()),
                            promise: code(Promise.resolve(1)) };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"admin": true, "plain": true, "own": true, "prim": 1,
               "weakMap": "DataCloneError:25", "weakSet": "DataCloneError:25",
               "promise": "DataCloneError:25"})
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
    // The entry's source; its chunks from source too.
    let (entry, chunks) = pidroid_core::jsbuild::test_support::base_sources()
        .expect("the base builds (the real tree is needed)");
    let rt = RuntimeHandle::spawn_with_modules(
        RuntimeLimits::default(),
        HashMap::new(),
        std::sync::Arc::new(AgentChunks::from_source(NoModules, chunks)),
    )
    .unwrap();
    match rt.load_module("agent", entry).await {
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
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
    let seen2 = seen.clone();
    let echo: HostFn = std::sync::Arc::new(move |m: Message| {
        *seen2.lock().unwrap() = m.bufs.clone();
        async move { Ok(m) }.boxed()
    });
    let host = HashMap::from([("echo".to_string(), echo)]);
    // The probe imports the loaded `agent` and `raw` modules by name.
    struct Loaded;
    impl ModuleSource for Loaded {
        fn resolve(&self, _base: &str, name: &str) -> Result<String, String> {
            Ok(name.to_string())
        }
        fn load(&self, name: &str) -> Result<ModuleCode, String> {
            Err(format!("{name} is not loaded"))
        }
    }
    let (entry, chunks) = pidroid_core::jsbuild::test_support::base_sources()
        .expect("the base builds (the real tree is needed)");
    let rt = RuntimeHandle::spawn_with_modules(
        RuntimeLimits::default(),
        host,
        std::sync::Arc::new(AgentChunks::from_source(Loaded, chunks)),
    )
    .unwrap();
    // The bundle takes `__host` off the global as it loads: keep it for this probe first.
    rt.load_module("raw", "export const host = globalThis.__host;".into())
        .await
        .unwrap();
    rt.load_module("agent", entry).await.unwrap();
    let body = r#"
        import { boundaryEncode, boundaryDecode } from "agent";
        import { host as __host } from "raw";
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
            hostGone: !("__host" in globalThis),
          };
        }"#;
    rt.load_module("t", body.to_string()).await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(60), rt.call("t", "f", "[]".into()))
        .await
        .expect("call did not finish within 60 s")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&out.json).unwrap(),
        json!({"a": true, "b0": true, "b1": true, "n": true, "keys": "a,b,n", "noB64": true, "hostGone": true})
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![(0..=255).collect::<Vec<u8>>(), vec![0, 0, 0], vec![1, 2]]
    );
}

// ---- fetch names its call by its signal ----

/// A shims-only runtime whose `fetch_open` records its arguments and refuses.
fn recording_fetch() -> (RuntimeHandle, std::sync::Arc<std::sync::Mutex<Vec<Value>>>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    let open: HostFn = std::sync::Arc::new(move |m: Message| {
        seen2
            .lock()
            .unwrap()
            .push(serde_json::from_str(&m.json).unwrap());
        async move { Err("CapabilityRequired: net:http://a.test".to_string()) }.boxed()
    });
    let host = HashMap::from([("fetch_open".to_string(), open)]);
    (
        RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap(),
        seen,
    )
}

/// The Phase 1 `pidroidCall` init key is gone: a string there names no call.
#[tokio::test]
async fn pidroid_call_key_is_ignored() {
    let (rt, seen) = recording_fetch();
    let k = "0123456789abcdef0123456789abcdef";
    let v = run_in(
        &rt,
        &format!(
            r#"try {{ await fetch("http://a.test/", {{ pidroidCall: "{k}" }}); return "ok"; }}
               catch (e) {{ return String(e.message); }}"#
        ),
    )
    .await;
    assert!(
        v.as_str().unwrap().starts_with("CapabilityRequired:"),
        "{v}"
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].get("call").is_none(), "{seen:?}");
}

/// A request's signal names the call through the lookup registered once (by the bundle's
/// approvals module): `init.signal`, a `Request`'s own, or an `AbortSignal.any` made from exactly
/// one call's signal. `pidroidContext` names nothing (plan 2c Task 5); the setter is gone after
/// its first use.
#[tokio::test]
async fn signal_names_the_call() {
    let (rt, seen) = recording_fetch();
    let k = "0123456789abcdef0123456789abcdef";
    let v = run_in(
        &rt,
        &format!(
            r#"const call = new AbortController();
               const set = globalThis.__pidroidSetCallLookup;
               set(s => (s === call.signal ? "{k}" : undefined));
               const refused = async (input, init) => {{
                 try {{ await fetch(input, init); return "ok"; }}
                 catch (e) {{ return String(e.message); }}
               }};
               const u = "http://a.test/";
               const named = await refused(u, {{ signal: call.signal }});
               await refused(new Request(u, {{ signal: call.signal }}));
               await refused(u, {{ signal: AbortSignal.any([call.signal, AbortSignal.timeout(60000)]) }});
               await refused(u, {{ signal: new AbortController().signal }});
               await refused(u, {{ pidroidContext: {{ abortSignal: call.signal }} }});
               let again;
               try {{ globalThis.__pidroidSetCallLookup(() => "x"); again = "no-throw"; }}
               catch (e) {{ again = e instanceof TypeError ? "TypeError" : String(e); }}
               let direct;
               try {{ set(() => "x"); direct = "set"; }} catch (e) {{ direct = String(e); }}
               await refused(u, {{ signal: new AbortController().signal }});
               return {{ named, again, direct, gone: !("__pidroidSetCallLookup" in globalThis) }};"#
        ),
    )
    .await;
    assert_eq!(v["again"], "TypeError", "{v}");
    assert_eq!(v["gone"], true, "{v}");
    assert!(
        v["direct"].as_str().unwrap().starts_with("TypeError"),
        "{v}"
    );
    assert!(
        v["named"]
            .as_str()
            .unwrap()
            .starts_with("CapabilityRequired:"),
        "{v}"
    );
    let seen = seen.lock().unwrap().clone();
    let calls: Vec<Option<&str>> = seen.iter().map(|o| o["call"].as_str()).collect();
    assert_eq!(
        calls,
        vec![Some(k), Some(k), Some(k), None, None, None],
        "{seen:?}"
    );
}

/// The host table has no prototype: a getter planted on `Object.prototype` for a host function
/// the table lacks never runs with the table as `this`, so it cannot capture it.
#[tokio::test]
async fn host_table_lookup_ignores_object_prototype() {
    let v = run(
        r#"const proto = Object.getPrototypeOf(globalThis.__host);
           let leaked = "none";
           Object.defineProperty(Object.prototype, "fetch_open", {
             configurable: true,
             get() { leaked = this === globalThis.__host ? "table" : "other"; return undefined; },
           });
           let message;
           try { await fetch("http://a.test/"); message = "ok"; } catch (e) { message = String(e.message); }
           delete Object.prototype.fetch_open;
           return { proto: proto === null, leaked, message };"#,
    )
    .await;
    assert_eq!(v["proto"], true, "{v}");
    assert_eq!(v["leaked"], "none", "{v}");
    assert!(
        v["message"]
            .as_str()
            .unwrap()
            .contains("no fetch_open host function"),
        "{v}"
    );
}

// ---- setImmediate ----

#[tokio::test]
async fn set_immediate_is_a_macrotask_in_fifo_order() {
    let v = run(r#"const log = [];
                   setImmediate((a, b) => log.push("i1" + a + b), "x", "y");
                   setImmediate(() => log.push("i2"));
                   queueMicrotask(() => log.push("m"));
                   Promise.resolve().then(() => log.push("p"));
                   log.push("sync");
                   await new Promise(r => setTimeout(r, 40));
                   return log;"#)
    .await;
    assert_eq!(v, json!(["sync", "m", "p", "i1xy", "i2"]));
}

#[tokio::test]
async fn set_immediate_queued_while_draining_runs_later_and_errors_are_reported() {
    let v = run(r#"const log = [];
                   setImmediate(() => { log.push("a"); setImmediate(() => log.push("c")); });
                   setImmediate(() => { throw new Error("boom") });
                   setImmediate(() => log.push("b"));
                   await new Promise(r => setTimeout(r, 60));
                   return log;"#)
    .await;
    assert_eq!(v, json!(["a", "b", "c"]));
}

#[tokio::test]
async fn clear_immediate_cancels() {
    let v = run(r#"const log = [];
                   const a = setImmediate(() => log.push("a"));
                   setImmediate(() => log.push("b"));
                   clearImmediate(a);
                   clearImmediate(a);
                   clearImmediate(undefined);
                   const only = setImmediate(() => log.push("never"));
                   clearImmediate(only);
                   const x = setImmediate(() => { clearImmediate(y); log.push("x") });
                   const y = setImmediate(() => log.push("y-should-not-run"));
                   await new Promise(r => setTimeout(r, 40));
                   return log;"#)
    .await;
    assert_eq!(v, json!(["b", "x"]));
}

#[tokio::test]
async fn set_immediate_rejects_a_non_function() {
    let v = run(r#"try { setImmediate("x"); return "no" } catch (e) { return e.name }"#).await;
    assert_eq!(v, "TypeError");
}

// ---- ReadableStream cancellation ----

const SRC: &str = r#"const state = { cancelled: 0, reason: undefined };
    const mk = () => new ReadableStream({
      pull(c) { c.enqueue(1); },
      cancel(r) { state.cancelled++; state.reason = r; },
    });"#;

#[tokio::test]
async fn tee_cancelling_both_branches_cancels_the_source() {
    let v = run(&format!(
        r#"{SRC}
           const [a, b] = mk().tee();
           const pa = a.cancel("ra"); // settles only once both branches are cancelled
           await new Promise(r => setTimeout(r, 10));
           const afterOne = state.cancelled;
           const pb = b.cancel("rb");
           await Promise.race([Promise.all([pa, pb]), new Promise((_, rej) => setTimeout(() => rej(new Error("hang")), 2000))]);
           return [afterOne, state.cancelled];"#
    ))
    .await;
    assert_eq!(v, json!([0, 1]));
}

#[tokio::test]
async fn tee_cancelled_branch_gets_no_more_chunks() {
    let v = run(&format!(
        r#"{SRC}
           const [a, b] = mk().tee();
           a.cancel();
           const r = b.getReader();
           for (let i = 0; i < 3; i++) await r.read();
           return state.cancelled;"#
    ))
    .await;
    assert_eq!(v, 0);
}

#[tokio::test]
async fn for_await_break_cancels_the_source_unless_prevent_cancel() {
    let v = run(&format!(
        r#"{SRC}
           for await (const _ of mk()) break;
           const kept = mk();
           for await (const _ of kept.values({{ preventCancel: true }})) break;
           kept.getReader().releaseLock;
           return state.cancelled;"#
    ))
    .await;
    assert_eq!(v, 1);
}

/// `redirect` is kept on a `Request` (and its copy); a mode the Fetch standard does not have throws.
#[tokio::test]
async fn request_redirect_modes() {
    let v = run(r#"const u = "https://example.com/a";
                   const r = new Request(u, { redirect: "manual" });
                   let error = null;
                   try { new Request(u, { redirect: "bogus" }); } catch (e) { error = e.name; }
                   return [r.redirect, new Request(r).redirect, new Request(u).redirect,
                           new Request(u, { redirect: "error" }).redirect, error];"#)
    .await;
    assert_eq!(
        v,
        json!(["manual", "manual", "follow", "error", "TypeError"])
    );
}

// ---- globals the extension libraries need ----

#[tokio::test]
async fn self_is_the_global_object() {
    let v = run(r#"return [self === globalThis, typeof self.fetch];"#).await;
    assert_eq!(v, json!([true, "function"]));
}

#[tokio::test]
async fn text_decoder_fatal_throws_type_error_on_invalid_utf8() {
    let v = run(r#"const bad = [
                     [0xff], [0x61, 0x80], [0xc0, 0x80], [0xed, 0xa0, 0x80], [0xf0, 0x9f], [0xf4, 0x90, 0x80, 0x80],
                   ];
                   const fatal = new TextDecoder("utf-8", { fatal: true });
                   const names = bad.map((b) => { try { fatal.decode(new Uint8Array(b)); return "no error"; } catch (e) { return e.name; } });
                   const lenient = new TextDecoder().decode(new Uint8Array([0x61, 0xff]));
                   // Valid text, a stream split mid-character, and a decoder still usable after an error.
                   const ok = fatal.decode(new Uint8Array([0xc3, 0xa9, 0xf0, 0x9f, 0x99, 0x82]));
                   const a = fatal.decode(new Uint8Array([0xf0, 0x9f]), { stream: true });
                   const b = fatal.decode(new Uint8Array([0x99, 0x82]), { stream: true });
                   let tail;
                   try { fatal.decode(new Uint8Array([0xf0, 0x9f]), { stream: true }); fatal.decode(); tail = "no error"; }
                   catch (e) { tail = e.name; }
                   const after = fatal.decode(new Uint8Array([0x62]));
                   return { names, lenient, ok, a, b, tail, after, flag: fatal.fatal, plain: new TextDecoder().fatal,
                            sub: (() => { try { fatal.decode(new Uint8Array([0xff]).subarray(0, 1)); } catch (e) { return e instanceof TypeError; } })() };"#)
    .await;
    assert_eq!(v["names"], json!(vec!["TypeError"; 6]), "{v}");
    assert_eq!(v["lenient"], "a\u{fffd}");
    assert_eq!(v["ok"], "é🙂");
    assert_eq!((v["a"].clone(), v["b"].clone()), (json!(""), json!("🙂")));
    assert_eq!(v["tail"], "TypeError");
    assert_eq!(v["after"], "b");
    assert_eq!(
        (v["flag"].clone(), v["plain"].clone()),
        (json!(true), json!(false))
    );
    assert_eq!(v["sub"], true);
}

#[tokio::test]
async fn text_decoder_ignore_bom() {
    let v = run(r#"const bytes = new Uint8Array([0xef, 0xbb, 0xbf, 0x61]);
                   const keep = new TextDecoder("utf-8", { ignoreBOM: true, fatal: true });
                   return [new TextDecoder().decode(bytes), keep.decode(bytes) === "\ufeffa", keep.ignoreBOM];"#)
    .await;
    assert_eq!(v, json!(["a", true, true]));
}

// ---- Blob ----

#[tokio::test]
async fn blob_constructor_and_readers() {
    let v = run(r#"const inner = new Blob(["xy"], { type: "text/x" });
                   const b = new Blob(["h\u00e9", new Uint8Array([0x21, 0x22]), new Uint8Array([1, 2, 3, 4]).subarray(1, 3),
                                       new Uint8Array([0x7a]).buffer, inner, 5], { type: "Text/Plain" });
                   const bytes = [...await b.bytes()];
                   const buf = await b.arrayBuffer();
                   const chunks = [];
                   for await (const c of b.stream()) chunks.push([...c]);
                   const sl = b.slice(1, -2, "A/B");
                   const empty = new Blob();
                   let bad = [];
                   for (const f of [() => new Blob("abc"), () => new Blob(5), () => new Blob(null)]) {
                     try { f(); bad.push("no error"); } catch (e) { bad.push(e.name); }
                   }
                   return { size: b.size, type: b.type, bytes, buf: buf instanceof ArrayBuffer && buf.byteLength,
                            text: await inner.text(), chunks: chunks.length, joined: chunks.flat(),
                            slice: [sl.size, sl.type, [...await sl.bytes()]],
                            slice2: [(await b.slice(-3).text()), b.slice(100).size, b.slice(3, 1).size],
                            emptyOk: [empty.size, empty.type, await empty.text(), (await empty.stream().getReader().read()).done],
                            badType: new Blob([], { type: "t\u00e9" }).type, bad,
                            tag: Object.prototype.toString.call(b), isBlob: b instanceof Blob };"#)
    .await;
    // "hé" is 3 bytes: 68 c3 a9; then 21 22; 02 03; 7a; "xy"; "5".
    let want: Vec<u8> = vec![0x68, 0xc3, 0xa9, 0x21, 0x22, 2, 3, 0x7a, 0x78, 0x79, 0x35];
    assert_eq!(v["bytes"], json!(want), "{v}");
    assert_eq!(v["size"], 11);
    assert_eq!(v["type"], "text/plain");
    assert_eq!(v["buf"], 11);
    assert_eq!(v["text"], "xy");
    assert_eq!(v["chunks"], 1);
    assert_eq!(v["joined"], json!(want));
    assert_eq!(v["slice"], json!([8, "a/b", &want[1..9]]));
    assert_eq!(v["slice2"], json!(["xy5", 0, 0]));
    assert_eq!(v["emptyOk"], json!([0, "", "", true]));
    assert_eq!(v["badType"], "");
    assert_eq!(v["bad"], json!(["TypeError", "TypeError", "TypeError"]));
    assert_eq!(v["tag"], "[object Blob]");
    assert_eq!(v["isBlob"], true);
}

#[tokio::test]
async fn blob_is_a_request_and_response_body() {
    let v = run(r#"const blob = new Blob(["hello ", "blob"], { type: "application/x-test" });
                   const req = new Request("https://example.com/", { method: "POST", body: blob });
                   const res = new Response(blob);
                   const own = new Response(blob, { headers: { "content-type": "text/own" } });
                   const plain = new Response(new Blob(["x"]));
                   const back = await new Response("zz", { headers: { "content-type": "a/b" } }).blob();
                   return { reqType: req.headers.get("content-type"), reqText: await req.text(),
                            resType: res.headers.get("content-type"), resText: await res.text(),
                            own: own.headers.get("content-type"), plain: plain.headers.get("content-type"),
                            back: [back.type, back.size] };"#)
    .await;
    assert_eq!(
        v,
        json!({"reqType": "application/x-test", "reqText": "hello blob",
               "resType": "application/x-test", "resText": "hello blob",
               "own": "text/own", "plain": null, "back": ["a/b", 2]})
    );
}

/// A host whose `fetch_open` records the request (and body) and answers `status`; its body is `chunks`.
fn answering_fetch(
    status: u16,
    chunks: Vec<Vec<u8>>,
) -> (
    RuntimeHandle,
    std::sync::Arc<std::sync::Mutex<Vec<(Value, Vec<Vec<u8>>)>>>,
    std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
) {
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let aborted = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let next = std::sync::Arc::new(std::sync::Mutex::new(0usize));
    let o = opened.clone();
    let open: HostFn = std::sync::Arc::new(move |m: Message| {
        o.lock()
            .unwrap()
            .push((serde_json::from_str(&m.json).unwrap(), m.bufs.clone()));
        let reply = json!({"id": 7, "status": status, "statusText": "", "url": "http://a.test/",
                           "headers": [["location", "http://a.test/next"]]});
        async move { Ok(Message::json(reply.to_string())) }.boxed()
    });
    let read: HostFn = std::sync::Arc::new(move |_m: Message| {
        let mut n = next.lock().unwrap();
        let reply = match chunks.get(*n) {
            Some(c) => {
                *n += 1;
                Message {
                    json: json!({"done": false, "chunk": {"$buf": 0}}).to_string(),
                    bufs: vec![c.clone()],
                }
            }
            None => Message::json(json!({"done": true}).to_string()),
        };
        async move { Ok(reply) }.boxed()
    });
    let a = aborted.clone();
    let abort: HostFn = std::sync::Arc::new(move |m: Message| {
        a.lock()
            .unwrap()
            .push(serde_json::from_str(&m.json).unwrap());
        async move { Ok(Message::json("{}")) }.boxed()
    });
    let host = HashMap::from([
        ("fetch_open".to_string(), open),
        ("fetch_read".to_string(), read),
        ("fetch_abort".to_string(), abort),
    ]);
    (
        RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap(),
        opened,
        aborted,
    )
}

#[tokio::test]
async fn fetch_sends_a_blob_body() {
    let (rt, opened, _) = answering_fetch(200, vec![b"ok".to_vec()]);
    let v = run_in(
        &rt,
        r#"const r = await fetch("http://a.test/", { method: "POST", body: new Blob(["ab", "cd"], { type: "text/q" }) });
           return [await r.text(), r.status];"#,
    )
    .await;
    assert_eq!(v, json!(["ok", 200]));
    let opened = opened.lock().unwrap();
    assert_eq!(opened[0].1, vec![b"abcd".to_vec()]);
    assert!(
        opened[0].0["headers"].to_string().contains("text/q"),
        "{:?}",
        opened[0].0
    );
}

/// What [`streaming_fetch`] was told.
#[derive(Default)]
struct Told {
    opened: Vec<Value>,
    /// The size of each `fetch_write`, and whether it was the last.
    written: Vec<(usize, bool)>,
    aborted: Vec<Value>,
}

type Opens = tokio::sync::watch::Sender<Option<Result<Value, String>>>;

/// A host that takes a request's body as `fetch_write` gives it, `room` chunks at once (a permit is a chunk that the
/// connection takes). `fetch_open` waits for what `answer` says, the last chunk (then 200) or an abort.
fn streaming_fetch(
    room: usize,
) -> (
    RuntimeHandle,
    std::sync::Arc<std::sync::Mutex<Told>>,
    std::sync::Arc<tokio::sync::Semaphore>,
    std::sync::Arc<Opens>,
) {
    let told = std::sync::Arc::new(std::sync::Mutex::new(Told::default()));
    let room = std::sync::Arc::new(tokio::sync::Semaphore::new(room));
    let answer: std::sync::Arc<Opens> = std::sync::Arc::new(tokio::sync::watch::Sender::new(None));
    let head = |status: u16| json!({"id": 7, "status": status, "statusText": "", "url": "http://a.test/", "headers": []});
    let (t, a) = (told.clone(), answer.clone());
    let open: HostFn = std::sync::Arc::new(move |m: Message| {
        t.lock()
            .unwrap()
            .opened
            .push(serde_json::from_str(&m.json).unwrap());
        let mut rx = a.subscribe();
        async move {
            let answer = rx.wait_for(|v| v.is_some()).await.unwrap().clone().unwrap();
            answer.map(|v| Message::json(v.to_string()))
        }
        .boxed()
    });
    let (t, a, r) = (told.clone(), answer.clone(), room.clone());
    let write: HostFn = std::sync::Arc::new(move |m: Message| {
        let args: Value = serde_json::from_str(&m.json).unwrap();
        let size = m.bufs.first().map_or(0, Vec::len);
        let done = args["done"] == json!(true);
        let (t, a, r) = (t.clone(), a.clone(), r.clone());
        async move {
            let mut rx = a.subscribe();
            tokio::select! {
                biased;
                _ = rx.wait_for(|v| v.is_some()) => return Ok(Message::json(r#"{"open":false}"#)),
                p = r.acquire() => p.unwrap().forget(),
            }
            t.lock().unwrap().written.push((size, done));
            if done {
                a.send_replace(Some(Ok(head(200))));
            }
            Ok(Message::json(r#"{"open":true}"#))
        }
        .boxed()
    });
    let (t, a) = (told.clone(), answer.clone());
    let abort: HostFn = std::sync::Arc::new(move |m: Message| {
        t.lock()
            .unwrap()
            .aborted
            .push(serde_json::from_str(&m.json).unwrap());
        a.send_if_modified(|v| {
            let first = v.is_none();
            v.get_or_insert(Err("Aborted: fetch was aborted".into()));
            first
        });
        async move { Ok(Message::json("{}")) }.boxed()
    });
    let host = HashMap::from([
        ("fetch_open".to_string(), open),
        ("fetch_write".to_string(), write),
        ("fetch_abort".to_string(), abort),
    ]);
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
    (rt, told, room, answer)
}

/// JS: a stream of `n` chunks of `size` bytes that counts how many were asked for, and says when it is cancelled.
const CHUNKS: &str = r#"globalThis.asked = 0; globalThis.cancelled = undefined;
    const source = (n, size) => new ReadableStream({
      pull(c) {
        if (asked === n) return c.close();
        asked++;
        c.enqueue(new Uint8Array(size).fill(asked));
      },
      cancel(reason) { globalThis.cancelled = String(reason?.message ?? reason); },
    }, { highWaterMark: 0 });
    const sleep = ms => new Promise(r => setTimeout(r, ms));"#;

#[tokio::test]
async fn a_stream_is_read_only_as_fast_as_it_is_sent() {
    let (rt, told, room, _) = streaming_fetch(0);
    let asked = async |rt: &RuntimeHandle| {
        run_in(
            rt,
            "await new Promise(r => setTimeout(r, 50)); return asked;",
        )
        .await
    };
    run_in(
        &rt,
        &format!(
            r#"{CHUNKS}
               globalThis.sent = fetch("http://a.test/", {{ method: "POST", body: source(6, 1000), duplex: "half" }});
               return true;"#
        ),
    )
    .await;
    // Nothing before the connection wants something: the first call has no bytes.
    assert_eq!(asked(&rt).await, json!(0));
    for n in 1..=4 {
        room.add_permits(1);
        assert_eq!(asked(&rt).await, json!(n));
    }
    room.add_permits(4);
    let v = run_in(&rt, "return (await sent).status;").await;
    assert_eq!(v, json!(200));
    let told = told.lock().unwrap();
    assert_eq!(told.opened[0]["body"], json!({"stream": true}));
    let mut want = vec![(0, false)];
    want.extend([(1000, false); 6]);
    want.push((0, true));
    assert_eq!(told.written, want);
}

#[tokio::test]
async fn duplex_full_throws() {
    let v = run(r#"const names = [];
                   for (const duplex of ["full", null, ""]) {
                     try { new Request("http://a.test/", { method: "POST", body: "x", duplex }); names.push("no"); }
                     catch (e) { names.push(e.name); }
                   }
                   return [...names, new Request("http://a.test/").duplex];"#)
    .await;
    assert_eq!(v, json!(["TypeError", "TypeError", "TypeError", "half"]));
}

#[tokio::test]
async fn a_stream_without_duplex_is_sent_whole() {
    let (rt, opened, _) = answering_fetch(200, vec![]);
    let v = run_in(
        &rt,
        &format!(
            r#"{CHUNKS}
               return (await fetch("http://a.test/", {{ method: "POST", body: source(3, 2) }})).status;"#
        ),
    )
    .await;
    assert_eq!(v, json!(200));
    let opened = opened.lock().unwrap();
    assert_eq!(opened[0].0["body"], json!({"$buf": 0}));
    assert_eq!(opened[0].1, vec![vec![1, 1, 2, 2, 3, 3]]);
}

/// A body that is no stream has nothing to be sent as it is read.
#[tokio::test]
async fn duplex_half_with_bytes_is_sent_whole() {
    let (rt, opened, _) = answering_fetch(200, vec![]);
    run_in(
        &rt,
        r#"await fetch("http://a.test/", { method: "POST", body: "abc", duplex: "half" }); return true;"#,
    )
    .await;
    assert_eq!(opened.lock().unwrap()[0].1, vec![b"abc".to_vec()]);
}

#[tokio::test]
async fn one_that_does_not_fit_in_memory_names_duplex_half() {
    let (rt, opened, _) = answering_fetch(200, vec![]);
    let v = run_in(
        &rt,
        &format!(
            r#"{CHUNKS}
               try {{ await fetch("http://a.test/", {{ method: "POST", body: source(1000, 1 << 20) }}); return "sent"; }}
               catch (e) {{ return [e.name, e.message, asked < 40, cancelled !== undefined]; }}"#
        ),
    )
    .await;
    assert_eq!(v[0], json!("TypeError"), "{v}");
    assert!(v[1].as_str().unwrap().contains(r#"duplex: "half""#), "{v}");
    assert_eq!((&v[2], &v[3]), (&json!(true), &json!(true)), "{v}");
    assert!(opened.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_error_in_the_stream_aborts_the_request() {
    for (pull, error) in [
        (
            r#"() => { throw new Error("disk gone"); }"#,
            "Error: disk gone",
        ),
        (r#"c => c.enqueue("text")"#, "TypeError: body chunk"),
    ] {
        let (rt, told, _, _) = streaming_fetch(100);
        let v = run_in(
            &rt,
            &format!(
                r#"const body = new ReadableStream({{ pull: {pull} }});
                   try {{ await fetch("http://a.test/", {{ method: "POST", body, duplex: "half" }}); return "sent"; }}
                   catch (e) {{ return `${{e.name}}: ${{e.message}}`; }}"#
            ),
        )
        .await;
        assert!(v.as_str().unwrap().starts_with(error), "{v}");
        let told = told.lock().unwrap();
        assert_eq!(told.aborted[0]["requestId"], told.opened[0]["requestId"]);
        assert!(told.written.iter().all(|(_, done)| !done));
    }
}

#[tokio::test]
async fn abort_cancels_the_stream() {
    let (rt, told, _, _) = streaming_fetch(3);
    let v = run_in(
        &rt,
        &format!(
            r#"{CHUNKS}
               const c = new AbortController();
               const sent = fetch("http://a.test/", {{ method: "POST", body: source(100, 10), duplex: "half", signal: c.signal }})
                 .then(() => "sent", e => e.message);
               await sleep(50);
               c.abort(new Error("stopped"));
               const got = await sent;
               await sleep(20);
               return [got, cancelled, asked < 10];"#
        ),
    )
    .await;
    assert_eq!(v, json!(["stopped", "stopped", true]));
    assert_eq!(told.lock().unwrap().aborted.len(), 1);
}

#[tokio::test]
async fn an_early_answer_cancels_the_stream() {
    let (rt, _, _, answer) = streaming_fetch(3);
    run_in(
        &rt,
        &format!(
            r#"{CHUNKS}
               globalThis.sent = fetch("http://a.test/", {{ method: "POST", body: source(100, 10), duplex: "half" }});
               await sleep(50); return true;"#
        ),
    )
    .await;
    answer.send_replace(Some(Ok(
        json!({"id": 7, "status": 401, "statusText": "", "url": "http://a.test/", "headers": []}),
    )));
    let v = run_in(&rt, "const r = await sent; await new Promise(r => setTimeout(r, 20)); return [r.status, cancelled !== undefined, asked < 10];").await;
    assert_eq!(v, json!([401, true, true]));
}

#[tokio::test]
async fn a_4_mib_chunk_is_split() {
    let (rt, told, _, _) = streaming_fetch(100);
    run_in(
        &rt,
        &format!(
            r#"{CHUNKS}
               await fetch("http://a.test/", {{ method: "POST", body: source(1, (4 << 20) + 1), duplex: "half" }}); return true;"#
        ),
    )
    .await;
    let mib = 1 << 20;
    assert_eq!(
        told.lock().unwrap().written,
        [
            (0, false),
            (mib, false),
            (mib, false),
            (mib, false),
            (mib, false),
            (1, false),
            (0, true)
        ]
    );
}

/// The body of a `Request` goes with it, and is not kept for the one that was given.
#[tokio::test]
async fn a_request_hands_its_stream_over() {
    let (rt, told, _, _) = streaming_fetch(100);
    let v = run_in(
        &rt,
        &format!(
            r#"{CHUNKS}
               const r = new Request("http://a.test/", {{ method: "POST", body: source(3, 10), duplex: "half" }});
               const status = (await fetch(r)).status;
               const again = await fetch(r).then(() => "sent", e => e.name);
               return [status, r.bodyUsed, again];"#
        ),
    )
    .await;
    assert_eq!(v, json!([200, true, "TypeError"]));
    assert_eq!(told.lock().unwrap().written.len(), 5);
}

#[tokio::test]
async fn fetch_redirect_error_rejects_on_a_3xx() {
    let (rt, opened, aborted) = answering_fetch(302, vec![]);
    let v = run_in(
        &rt,
        r#"let name = "resolved", message = "";
           try { await fetch("http://a.test/", { redirect: "error" }); } catch (e) { name = e.name; message = e.message; }
           const manual = await fetch("http://a.test/", { redirect: "manual" });
           const follow = await fetch("http://a.test/");
           return { name, message, manual: manual.status, follow: follow.status };"#,
    )
    .await;
    assert_eq!(v["name"], "TypeError", "{v}");
    assert!(v["message"].as_str().unwrap().contains("302"), "{v}");
    assert_eq!(v["manual"], 302);
    // Rust follows redirects itself for the default mode, so the shim's answer is whatever Rust returned.
    assert_eq!(v["follow"], 302);
    let opened = opened.lock().unwrap();
    assert_eq!(opened[0].0["redirect"], "manual");
    assert_eq!(opened[1].0["redirect"], "manual");
    assert!(opened[2].0.get("redirect").is_none());
    // The refused answer's connection is released.
    assert_eq!(aborted.lock().unwrap()[0], json!({"id": 7}));
}

#[tokio::test]
async fn fetch_redirect_error_passes_other_answers() {
    let (rt, opened, _) = answering_fetch(200, vec![b"fine".to_vec()]);
    let v = run_in(
        &rt,
        r#"const r = await fetch(new Request("http://a.test/", { redirect: "error" }));
           return [r.status, await r.text()];"#,
    )
    .await;
    assert_eq!(v, json!([200, "fine"]));
    assert_eq!(opened.lock().unwrap()[0].0["redirect"], "manual");
}

// ---- streams ----

/// A readable of `chunks` that counts its pulls.
const SOURCE: &str = r#"const mkSource = (chunks, log = {}) => {
      let i = 0;
      log.pulls = 0;
      return new ReadableStream({
        pull(c) { log.pulls++; if (i < chunks.length) c.enqueue(chunks[i++]); else c.close(); },
        cancel(r) { log.cancelled = r ?? true; },
      }, { highWaterMark: 0 });
    };
    const collect = async (rs) => { const out = []; for await (const c of rs) out.push(c); return out; };"#;

#[tokio::test]
async fn pipe_through_transform_with_flush() {
    let v = run(&format!(
        r#"{SOURCE}
           const seen = [];
           const t = new TransformStream({{
             transform(chunk, c) {{ seen.push(chunk); c.enqueue(chunk.toUpperCase()); c.enqueue(chunk + "!"); }},
             flush(c) {{ c.enqueue("END"); }},
           }});
           const out = await collect(mkSource(["a", "b", "c"]).pipeThrough(t));
           return {{ out, seen }};"#
    ))
    .await;
    assert_eq!(
        v,
        json!({"out": ["A", "a!", "B", "b!", "C", "c!", "END"], "seen": ["a", "b", "c"]})
    );
}

#[tokio::test]
async fn identity_transform_and_async_transform_keep_order() {
    let v = run(&format!(
        r#"{SOURCE}
           const id = await collect(mkSource([1, 2, 3]).pipeThrough(new TransformStream()));
           const slowFirst = new TransformStream({{
             async transform(chunk, c) {{ await new Promise((r) => setTimeout(r, chunk === 1 ? 30 : 1)); c.enqueue(chunk * 10); }},
           }});
           const ordered = await collect(mkSource([1, 2, 3, 4]).pipeThrough(slowFirst));
           const empty = await collect(mkSource([]).pipeThrough(new TransformStream({{ flush(c) {{ c.enqueue("only"); }} }})));
           return {{ id, ordered, empty }};"#
    ))
    .await;
    assert_eq!(
        v,
        json!({"id": [1, 2, 3], "ordered": [10, 20, 30, 40], "empty": ["only"]})
    );
}

#[tokio::test]
async fn transform_error_errors_the_readable_and_cancels_the_source() {
    let v = run(&format!(
        r#"{SOURCE}
           const log = {{}};
           const boom = new Error("boom");
           const t = new TransformStream({{ transform(chunk, c) {{ if (chunk === 2) throw boom; c.enqueue(chunk); }} }});
           const r = mkSource([1, 2, 3, 4], log).pipeThrough(t).getReader();
           const first = await r.read();
           let err;
           try {{ await r.read(); }} catch (e) {{ err = e; }}
           await new Promise((res) => setTimeout(res, 10));
           let closed;
           try {{ await r.closed; }} catch (e) {{ closed = e; }}
           return {{ first, same: err === boom, closedSame: closed === boom, cancelled: log.cancelled !== undefined,
                    pulls: log.pulls }};"#
    ))
    .await;
    assert_eq!(v["first"], json!({"value": 1, "done": false}));
    assert_eq!(v["same"], true, "{v}");
    assert_eq!(v["closedSame"], true, "{v}");
    assert_eq!(v["cancelled"], true, "{v}");
    assert!(v["pulls"].as_u64().unwrap() <= 4, "{v}");
}

#[tokio::test]
async fn flush_error_errors_the_readable() {
    let v = run(&format!(
        r#"{SOURCE}
           const boom = new Error("flush");
           const t = new TransformStream({{ flush() {{ throw boom; }} }});
           const out = [];
           let err;
           try {{ for await (const c of mkSource([1, 2]).pipeThrough(t)) out.push(c); }} catch (e) {{ err = e; }}
           return {{ out, same: err === boom }};"#
    ))
    .await;
    assert_eq!(v, json!({"out": [1, 2], "same": true}));
}

#[tokio::test]
async fn source_error_reaches_the_reader_through_the_transform() {
    let v = run(r#"const boom = new Error("src");
                   let n = 0;
                   const src = new ReadableStream({ pull(c) { if (n++ < 2) c.enqueue(n); else c.error(boom); } }, { highWaterMark: 0 });
                   const out = [];
                   let err;
                   try { for await (const c of src.pipeThrough(new TransformStream())) out.push(c); } catch (e) { err = e; }
                   return { out, same: err === boom };"#)
    .await;
    assert_eq!(v, json!({"out": [1, 2], "same": true}));
}

#[tokio::test]
async fn transform_applies_backpressure_to_the_source() {
    let v = run(&format!(
        r#"{SOURCE}
           const log = {{}};
           const out = mkSource(Array.from({{ length: 100 }}, (_, i) => i), log).pipeThrough(new TransformStream());
           await new Promise((r) => setTimeout(r, 30));
           const idle = log.pulls; // nobody reads: the pipe fills its queues and stops
           const r = out.getReader();
           for (let i = 0; i < 10; i++) await r.read();
           await new Promise((r) => setTimeout(r, 30));
           return {{ idle, afterTen: log.pulls }};"#
    ))
    .await;
    let idle = v["idle"].as_u64().unwrap();
    let after = v["afterTen"].as_u64().unwrap();
    assert!(idle <= 4, "a pipe of unread chunks must stall: {v}");
    assert!((10..=16).contains(&after), "{v}");
}

#[tokio::test]
async fn reader_cancel_cancels_the_source_through_the_transform() {
    let v = run(&format!(
        r#"{SOURCE}
           const log = {{}};
           const r = mkSource([1, 2, 3, 4, 5, 6], log).pipeThrough(new TransformStream()).getReader();
           await r.read();
           await r.cancel("stop");
           await new Promise((res) => setTimeout(res, 20));
           return log.cancelled;"#
    ))
    .await;
    assert_eq!(v, "stop");
}

#[tokio::test]
async fn writable_stream_writes_in_order_and_closes() {
    let v = run(r#"const log = [];
                   const ws = new WritableStream({
                     start() { log.push("start"); },
                     async write(chunk) { await new Promise((r) => setTimeout(r, chunk === "a" ? 20 : 1)); log.push("w" + chunk); },
                     close() { log.push("close"); },
                   });
                   const w = ws.getWriter();
                   const ds = [w.desiredSize];
                   const p = [w.write("a"), w.write("b"), w.write("c")];
                   ds.push(w.desiredSize);
                   await w.ready;
                   await Promise.all(p);
                   await w.close();
                   await w.closed;
                   let afterClose;
                   try { await w.write("d"); } catch (e) { afterClose = e.name; }
                   let second;
                   try { ws.getWriter(); } catch (e) { second = e.name; }
                   w.releaseLock();
                   return { log, ds, afterClose, second, locked: ws.locked };"#)
    .await;
    assert_eq!(
        v,
        json!({"log": ["start", "wa", "wb", "wc", "close"], "ds": [1, -2], "afterClose": "TypeError",
               "second": "TypeError", "locked": false})
    );
}

#[tokio::test]
async fn writable_sink_error_errors_the_stream() {
    let v = run(r#"const boom = new Error("sink");
                   const ws = new WritableStream({ write(chunk) { if (chunk === 2) throw boom; } });
                   const w = ws.getWriter();
                   await w.write(1);
                   let e2, e3, closed, ready;
                   try { await w.write(2); } catch (e) { e2 = e; }
                   try { await w.write(3); } catch (e) { e3 = e; }
                   try { await w.closed; } catch (e) { closed = e; }
                   try { await w.ready; } catch (e) { ready = e; }
                   return [e2 === boom, e3 === boom, closed === boom, ready === boom];"#)
    .await;
    assert_eq!(v, json!([true, true, true, true]));
}

#[tokio::test]
async fn pipe_to_a_writable_and_abort_signals() {
    let v = run(&format!(
        r#"{SOURCE}
           const got = [];
           let closed = false;
           await mkSource([1, 2, 3]).pipeTo(new WritableStream({{ write(c) {{ got.push(c); }}, close() {{ closed = true; }} }}));
           // A failing sink cancels the source.
           const log = {{}};
           const boom = new Error("w");
           let err;
           try {{ await mkSource([1, 2, 3], log).pipeTo(new WritableStream({{ write() {{ throw boom; }} }})); }} catch (e) {{ err = e; }}
           // A failing source aborts the sink.
           let aborted;
           const bad = new ReadableStream({{ pull(c) {{ c.error(boom); }} }});
           let err2;
           try {{ await bad.pipeTo(new WritableStream({{ abort(r) {{ aborted = r; }} }})); }} catch (e) {{ err2 = e; }}
           // preventClose leaves the sink open.
           let closed2 = false;
           const ws = new WritableStream({{ close() {{ closed2 = true; }} }});
           await mkSource([1]).pipeTo(ws, {{ preventClose: true }});
           const reusable = !ws.locked;
           const locked = mkSource([1]);
           locked.getReader();
           let lockedErr;
           try {{ await locked.pipeTo(new WritableStream()); }} catch (e) {{ lockedErr = e.name; }}
           return {{ got, closed, sinkErr: err === boom, cancelled: log.cancelled !== undefined, srcErr: err2 === boom,
                    aborted: aborted === boom, closed2, reusable, lockedErr }};"#
    ))
    .await;
    assert_eq!(
        v,
        json!({"got": [1, 2, 3], "closed": true, "sinkErr": true, "cancelled": true, "srcErr": true,
               "aborted": true, "closed2": false, "reusable": true, "lockedErr": "TypeError"})
    );
}

#[tokio::test]
async fn pipe_to_honours_an_abort_signal() {
    let v = run(r#"const ac = new AbortController();
                   let cancelled;
                   const src = new ReadableStream({ pull(c) { c.enqueue(1); }, cancel(r) { cancelled = r; } }, { highWaterMark: 0 });
                   const ws = new WritableStream({ async write() { await new Promise((r) => setTimeout(r, 5)); } });
                   const p = src.pipeTo(ws, { signal: ac.signal });
                   await new Promise((r) => setTimeout(r, 20));
                   ac.abort("why");
                   let err;
                   try { await p; } catch (e) { err = e; }
                   let pre;
                   try { await new ReadableStream().pipeTo(new WritableStream(), { signal: AbortSignal.abort("early") }); } catch (e) { pre = e; }
                   return { err, cancelled, pre };"#)
    .await;
    assert_eq!(v, json!({"err": "why", "cancelled": "why", "pre": "early"}));
}

#[tokio::test]
async fn pipe_through_a_fetch_body() {
    let (rt, _, _) = answering_fetch(
        200,
        vec![
            b"he".to_vec(),
            b"llo ".to_vec(),
            "w\u{f6}rld".as_bytes().to_vec(),
        ],
    );
    let v = run_in(
        &rt,
        r#"const r = await fetch("http://a.test/");
           const upper = new TransformStream({
             transform(chunk, c) { c.enqueue(new TextDecoder().decode(chunk).toUpperCase()); },
             flush(c) { c.enqueue("."); },
           });
           const out = [];
           for await (const s of r.body.pipeThrough(upper)) out.push(s);
           return out.join("");"#,
    )
    .await;
    assert_eq!(v, "HELLO WÖRLD.");
}

#[tokio::test]
async fn transform_and_pipe_misuse_throws_type_errors() {
    let v = run(r#"const names = [];
                   const t = (f) => { try { f(); names.push("no error"); } catch (e) { names.push(e.name); } };
                   t(() => new ReadableStream().pipeThrough({}));
                   t(() => new TransformStream({ readableType: "bytes" }));
                   t(() => new WritableStream({}, { highWaterMark: -1 }));
                   const rs = new ReadableStream();
                   rs.getReader();
                   t(() => rs.pipeThrough(new TransformStream()));
                   const ts = new TransformStream();
                   ts.writable.getWriter();
                   t(() => new ReadableStream().pipeThrough(ts));
                   return [names, ts.readable instanceof ReadableStream, ts.writable instanceof WritableStream];"#)
    .await;
    assert_eq!(
        v,
        json!([
            [
                "TypeError",
                "RangeError",
                "RangeError",
                "TypeError",
                "TypeError"
            ],
            true,
            true
        ])
    );
}

// ---- the synchronous ECDSA P-256 natives behind node:crypto verify ----

/// The same vectors as runtime-js/test/node-crypto-verify.test.mjs: a key's SPKI, a message, a DER signature valid
/// and with one bit flipped, and a P-384 SPKI.
const P256_VECTOR: &str = r#"const hex = (s) => Uint8Array.from(s.match(/../g) ?? [], (h) => parseInt(h, 16));
    const spki = hex("3059301306072a8648ce3d020106082a8648ce3d0301070342000406f4f243b89dffa479c1b7d8be61458185e9f45a9bfd2e6a7c80519c49758fb75bd0e5316fcc4d506581d1d9c35e0808a0066569730e3648fe39a6158e6b9711");
    const msg = hex("706964726f696420656364736120766563746f72");
    const sig = hex("304502210090587e9184c68d122828757a4985555c89047edcff960b4c7d33844f79a1f39b0220672613f2247aaa1cb1cd34b169bfebf90e7f0549b531fecd47d765020ca6f369");
    const bad = hex("304502210090587e9184c68d122828757a4985555c89047edcff960b4c7d33844f79a1f39b0220672613f2247aaa1cb1cd34b169bfebf90e7f0549b531fecd47d765020ca7f369");
    const p384 = hex("3076301006072a8648ce3d020106052b81040022036200042423cac682b811c754a992fec8484ef1626c99fc8395a207e3eb8ee2eca47be61a2d1da6561a9ddae52d8f53488a1c9bd3cf0bcfce3a3e1477165f24103cbc2cc8252acaf1ebcf85e57573889a03572da713ad720655adbbc56ce5e3aff224aa");
    const N = globalThis.__native;
    const thrown = (f) => { try { f(); return "no error"; } catch (e) { return String(e.message); } };"#;

#[tokio::test]
async fn p256_verify_der_accepts_valid_and_refuses_tampered() {
    let v = run(&format!(
        r#"{P256_VECTOR}
           const point = N.p256PointFromSpki(spki);
           // The JWK form's point is 04 || x || y of the same key.
           const jwkPoint = Uint8Array.from(atob("BvTyQ7id/6R5wbfYvmFFgYXp9Fqb/S5qfIBRnEl1j7c=").split("").concat(
             atob("W9DlMW/MTVBlgdHZw14ICKAGZWlzDjZI/jmmFY5rlxE=").split("")).map((c) => c.charCodeAt(0)));
           const jwkFull = new Uint8Array(65); jwkFull[0] = 4; jwkFull.set(jwkPoint, 1);
           return {{
             len: point.length, first: point[0], jwkSame: point.every((b, i) => b === jwkFull[i]),
             valid: N.p256VerifyDer(point, msg, sig),
             viaJwk: N.p256VerifyDer(jwkFull, msg, sig),
             tamperedSig: N.p256VerifyDer(point, msg, bad),
             tamperedMsg: N.p256VerifyDer(point, hex("00"), sig),
             empty: [N.p256VerifyDer(point, msg, new Uint8Array(0)), N.p256VerifyDer(point, new Uint8Array(0), sig),
                     N.p256VerifyDer(point, msg, sig.subarray(0, 30)), N.p256VerifyDer(point, msg, new Uint8Array(500).fill(0xff))],
           }};"#
    ))
    .await;
    assert_eq!(v["len"], 65);
    assert_eq!(v["first"], 4);
    assert_eq!(v["jwkSame"], true, "{v}");
    assert_eq!(v["valid"], true);
    assert_eq!(v["viaJwk"], true);
    assert_eq!(v["tamperedSig"], false);
    assert_eq!(v["tamperedMsg"], false);
    assert_eq!(v["empty"], json!([false, false, false, false]));
}

#[tokio::test]
async fn p256_natives_refuse_malformed_input_without_panicking() {
    let v = run(&format!(
        r#"{P256_VECTOR}
           const point = N.p256PointFromSpki(spki);
           const junk = [new Uint8Array(0), new Uint8Array([0x30]), new Uint8Array([0x30, 0x84, 0xff, 0xff, 0xff, 0xff]),
                         spki.subarray(0, 40), new Uint8Array(200).fill(0x30)];
           const spkiErrors = junk.map((d) => thrown(() => N.p256PointFromSpki(d)));
           const badPoints = [new Uint8Array(0), point.subarray(0, 64), new Uint8Array(65), new Uint8Array(65).fill(4)]
             .map((p) => thrown(() => N.p256VerifyDer(p, msg, sig)));
           // Off the curve: aws-lc-rs refuses it at verify time, which is false.
           const offCurve = new Uint8Array(65).fill(1); offCurve[0] = 4;
           return {{ spkiErrors, badPoints, p384: thrown(() => N.p256PointFromSpki(p384)),
                    offCurve: N.p256VerifyDer(offCurve, msg, sig), args: thrown(() => N.p256VerifyDer("x", msg, sig)) }};"#
    ))
    .await;
    for e in v["spkiErrors"].as_array().unwrap() {
        assert!(e.as_str().unwrap().starts_with("DataError"), "{v}");
    }
    assert_eq!(
        v["badPoints"][0]
            .as_str()
            .map(|s| s.starts_with("DataError")),
        Some(true),
        "{v}"
    );
    assert_eq!(
        v["badPoints"][1]
            .as_str()
            .map(|s| s.starts_with("DataError")),
        Some(true),
        "{v}"
    );
    // A 65-byte point that is not a curve point is `false`, not an exception.
    assert_eq!(v["offCurve"], false, "{v}");
    assert!(v["p384"].as_str().unwrap().contains("P-256"), "{v}");
    assert!(
        v["args"].as_str().unwrap().len() > 0 && v["args"] != "no error",
        "{v}"
    );
}

/// The `node:crypto` shim as the device runs it: bundled with the agent's Node shims and loaded into QuickJS, where
/// `verify` reaches the real `aws-lc-rs` natives. Vectors are those of `P256_VECTOR`.
#[tokio::test]
async fn bundled_node_crypto_verifies_in_quickjs() {
    let source = r#"
        import { verify, createVerify, createPublicKey } from "node:crypto";
        const hex = (s) => Uint8Array.from(s.match(/../g) ?? [], (h) => parseInt(h, 16));
        const pem = "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEBvTyQ7id/6R5wbfYvmFFgYXp9Fqb\n/S5qfIBRnEl1j7db0OUxb8xNUGWB0dnDXggIoAZlaXMONkj+OaYVjmuXEQ==\n-----END PUBLIC KEY-----\n";
        const msg = hex("706964726f696420656364736120766563746f72");
        const sig = hex("304502210090587e9184c68d122828757a4985555c89047edcff960b4c7d33844f79a1f39b0220672613f2247aaa1cb1cd34b169bfebf90e7f0549b531fecd47d765020ca6f369");
        const bad = hex("304502210090587e9184c68d122828757a4985555c89047edcff960b4c7d33844f79a1f39b0220672613f2247aaa1cb1cd34b169bfebf90e7f0549b531fecd47d765020ca7f369");
        const custom = { _isCustomKey: true, _pem: pem };
        export async function f() {
          return {
            pem: [verify("sha256", msg, pem, sig), verify("sha256", msg, pem, bad)],
            custom: [verify("sha256", msg, custom, sig), verify("sha256", msg, custom, bad)],
            createVerify: [createVerify("SHA256").update(msg).verify(createPublicKey(pem), sig),
                           createVerify("SHA256").update(msg).verify(createPublicKey(pem), bad)],
            leadingSpace: verify("sha256", msg, new TextEncoder().encode("\n  " + pem), sig),
            other: (() => { try { verify("sha1", msg, pem, sig); return "no error"; } catch (e) { return e.message; } })(),
          };
        }"#;
    let Some(bundle) = pidroid_core::jsbuild::test_support::bundle_module(source) else {
        return;
    };
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module("t", bundle).await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(30), rt.call("t", "f", "[]".into()))
        .await
        .expect("call did not finish within 30 s")
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["pem"], json!([true, false]), "{v}");
    assert_eq!(v["custom"], json!([true, false]), "{v}");
    assert_eq!(v["createVerify"], json!([true, false]), "{v}");
    assert_eq!(v["leadingSpace"], true, "{v}");
    assert!(
        v["other"]
            .as_str()
            .unwrap()
            .contains("unavailable in PiDroid"),
        "{v}"
    );
}

// ---- pipe abort, writable abort, redirect without Location ----

#[tokio::test]
async fn pipe_to_with_a_pre_aborted_signal_aborts_and_cancels() {
    let v = run(r#"let cancelled, aborted;
                   const src = new ReadableStream({ pull(c) { c.enqueue(1); }, cancel(r) { cancelled = r; } });
                   const ws = new WritableStream({ abort(r) { aborted = r; } });
                   let err;
                   try { await src.pipeTo(ws, { signal: AbortSignal.abort("early") }); } catch (e) { err = e; }
                   // With both prevent flags set, nothing is aborted or cancelled, and the locks are released.
                   let c2, a2;
                   const src2 = new ReadableStream({ cancel(r) { c2 = r; } });
                   const ws2 = new WritableStream({ abort(r) { a2 = r; } });
                   let err2;
                   try { await src2.pipeTo(ws2, { signal: AbortSignal.abort("e2"), preventAbort: true, preventCancel: true }); } catch (e) { err2 = e; }
                   return { err, cancelled, aborted, err2, c2, a2, unlocked: !src2.locked && !ws2.locked };"#)
    .await;
    assert_eq!(
        v,
        json!({"err": "early", "cancelled": "early", "aborted": "early", "err2": "e2", "unlocked": true})
    );
}

#[tokio::test]
async fn pipe_to_abort_wakes_a_pipe_with_prevent_flags() {
    let v = run(r#"const ac = new AbortController();
                   // The source never produces: the pipe waits in read().
                   const src = new ReadableStream({ pull() { return new Promise(() => {}); } });
                   const p1 = src.pipeTo(new WritableStream(), { signal: ac.signal, preventAbort: true, preventCancel: true });
                   // The sink never finishes a write: the pipe waits on writer.ready.
                   const src2 = new ReadableStream({ pull(c) { c.enqueue(1); } }, { highWaterMark: 0 });
                   const ac2 = new AbortController();
                   const p2 = src2.pipeTo(new WritableStream({ write() { return new Promise(() => {}); } }), { signal: ac2.signal, preventAbort: true, preventCancel: true });
                   await new Promise((r) => setTimeout(r, 20));
                   ac.abort("a1"); ac2.abort("a2");
                   const settle = (p) => Promise.race([p.then(() => "resolved", (e) => e), new Promise((r) => setTimeout(() => r("hung"), 500))]);
                   return [await settle(p1), await settle(p2)];"#)
    .await;
    assert_eq!(v, json!(["a1", "a2"]));
}

#[tokio::test]
async fn writable_abort_waits_for_the_write_in_flight() {
    let v = run(r#"const log = [];
                   const ws = new WritableStream({
                     async write() { log.push("write start"); await new Promise((r) => setTimeout(r, 30)); log.push("write end"); },
                     abort() { log.push("abort"); },
                   });
                   const w = ws.getWriter();
                   w.write("a").catch(() => {});
                   await new Promise((r) => setTimeout(r, 5));
                   await w.abort("x");
                   return log;"#)
    .await;
    assert_eq!(v, json!(["write start", "write end", "abort"]));
}

#[tokio::test]
async fn fetch_redirect_error_needs_a_location_header() {
    // A 302 without Location is an answer, not a redirect.
    let opened = std::sync::Arc::new(std::sync::Mutex::new(0));
    let o = opened.clone();
    let open: HostFn = std::sync::Arc::new(move |_m: Message| {
        *o.lock().unwrap() += 1;
        let reply = json!({"id": 3, "status": 302, "statusText": "", "url": "http://a.test/", "headers": []});
        async move { Ok(Message::json(reply.to_string())) }.boxed()
    });
    let read: HostFn = std::sync::Arc::new(|_m: Message| {
        async move { Ok(Message::json(json!({"done": true}).to_string())) }.boxed()
    });
    let host = HashMap::from([
        ("fetch_open".to_string(), open),
        ("fetch_read".to_string(), read),
    ]);
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
    let v = run_in(
        &rt,
        r#"const r = await fetch("http://a.test/", { redirect: "error" }); return r.status;"#,
    )
    .await;
    assert_eq!(v, 302);
    assert_eq!(*opened.lock().unwrap(), 1);
}
