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
async fn compression_stream_slots_are_capped_and_freed() {
    let v = run(r#"const open = async (fmt = "deflate") => {
                       const cs = new CompressionStream(fmt);
                       const w = cs.writable.getWriter();
                       await w.write(new Uint8Array([1, 2, 3]));
                       return { cs, w };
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
                   await b.cs.readable.cancel("done");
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

/// `redirect: "manual"` is kept on a `Request` (and its copy); other modes but `follow` throw.
#[tokio::test]
async fn request_redirect_manual() {
    let v = run(r#"const u = "https://example.com/a";
                   const r = new Request(u, { redirect: "manual" });
                   let error = null;
                   try { new Request(u, { redirect: "error" }); } catch (e) { error = e.name; }
                   return [r.redirect, new Request(r).redirect, new Request(u).redirect, error];"#)
    .await;
    assert_eq!(v, json!(["manual", "manual", "follow", "TypeError"]));
}
