use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::FutureExt;
use pidroid_core::boundary::Bufs;
use pidroid_core::runtime::{
    json_host_fn, HostFn, Message, ModuleCode, ModuleSource, NoModules, RuntimeError,
    RuntimeHandle, RuntimeLimits, MAX_CALL_BUFS, MAX_CALL_BYTES,
};
use serde_json::json;

fn host(fns: Vec<(&str, HostFn)>) -> HashMap<String, HostFn> {
    fns.into_iter().map(|(n, f)| (n.to_string(), f)).collect()
}

fn echo() -> HostFn {
    json_host_fn(|s: String| async move { Ok(s) })
}

#[tokio::test]
async fn call_returns_json() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        "export async function f(a, b){ return {x: a.n + b} }".into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "f", r#"[{"n":1},2]"#.into()).await.unwrap();
    assert_eq!(out, Message::json(r#"{"x":3}"#));
}

#[tokio::test]
async fn host_fn_roundtrip() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("echo", echo())])).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){ return await __host.echo('{"$bigint":"5"}') }"#.into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "f", "[]".into()).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v, json!([r#"{"$bigint":"5"}"#, []]));
}

#[tokio::test]
async fn concurrent_calls() {
    let sleep: HostFn = json_host_fn(|s: String| async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        Ok(s)
    });
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("sleep", sleep)])).unwrap();
    rt.load_module(
        "m",
        r#"export async function slow(){ await __host.sleep("null"); return "slow" }
           export function fast(){ return "fast" }"#
            .into(),
    )
    .await
    .unwrap();
    let start = Instant::now();
    let slow = async {
        let r = rt.call("m", "slow", "[]".into()).await.unwrap();
        (r, start.elapsed())
    };
    let fast = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let r = rt.call("m", "fast", "[]".into()).await.unwrap();
        (r, start.elapsed())
    };
    let ((slow_r, slow_t), (fast_r, fast_t)) = tokio::join!(slow, fast);
    assert_eq!(slow_r.json, r#""slow""#);
    assert_eq!(fast_r.json, r#""fast""#);
    assert!(
        fast_t < slow_t,
        "fast {fast_t:?} should finish before slow {slow_t:?}"
    );
    assert!(
        fast_t < Duration::from_millis(400),
        "fast call was blocked: {fast_t:?}"
    );
    assert!(slow_t >= Duration::from_millis(500));
}

#[tokio::test]
async fn host_fn_error_rejects() {
    let fail: HostFn = json_host_fn(|_s: String| async move { Err("SqlError: x".to_string()) });
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("fail", fail)])).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){
             try { await __host.fail("{}"); return "no-throw" }
             catch (e) { return { isError: e instanceof Error, message: e.message } }
           }"#
        .into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "f", "[]".into()).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"isError": true, "message": "SqlError: x"})
    );
}

#[tokio::test]
async fn timers_progress_between_calls() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function arm(){ setTimeout(() => globalThis.done = true, 50); return null }
           export function check(){ return globalThis.done === true }"#
            .into(),
    )
    .await
    .unwrap();
    rt.call("m", "arm", "[]".into()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        rt.call("m", "check", "[]".into()).await.unwrap().json,
        "true"
    );
}

#[tokio::test]
async fn boundary_values_cross_call() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function f(b, n){
             return { isBytes: b instanceof Uint8Array, bytes: Array.from(b), big: n === 2n ** 70n,
                      out: new Uint8Array([1, 2, 3]), outBig: n + 1n, skip: undefined, buf: new ArrayBuffer(2) }
           }"#
            .into(),
    )
    .await
    .unwrap();
    let n = (1u128 << 70).to_string();
    let args = Message {
        json: format!(r#"[{{"$buf":0}},{{"$bigint":"{n}"}}]"#),
        bufs: vec![vec![0, 255]],
    };
    let out = rt.call("m", "f", args).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "isBytes": true, "bytes": [0, 255], "big": true,
            "out": {"$buf": 0}, "outBig": {"$bigint": ((1u128 << 70) + 1).to_string()},
            "buf": {"$buf": 1}
        })
    );
    assert_eq!(out.bufs, vec![vec![1, 2, 3], vec![0, 0]]);
}

#[tokio::test]
async fn js_throw_is_js_error() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        "export async function f(){ throw new TypeError('boom') }".into(),
    )
    .await
    .unwrap();
    let err = rt.call("m", "f", "[]".into()).await.unwrap_err();
    assert!(
        matches!(&err, pidroid_core::runtime::RuntimeError::Js(m) if m.contains("boom")),
        "{err:?}"
    );
    let err = rt.call("nope", "f", "[]".into()).await.unwrap_err();
    assert!(matches!(err, pidroid_core::runtime::RuntimeError::Js(_)));
    let err = rt
        .load_module("bad", "export function (".into())
        .await
        .unwrap_err();
    assert!(matches!(err, pidroid_core::runtime::RuntimeError::Js(_)));
}

#[tokio::test]
async fn host_futures_progress_between_calls() {
    let sleep: HostFn = json_host_fn(|s: String| async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        Ok(s)
    });
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("sleep", sleep)])).unwrap();
    rt.load_module(
        "m",
        r#"export function arm(){ __host.sleep("1").then(() => { globalThis.done = true }); return null }
           export function check(){ return globalThis.done === true }"#
            .into(),
    )
    .await
    .unwrap();
    rt.call("m", "arm", "[]".into()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        rt.call("m", "check", "[]".into()).await.unwrap().json,
        "true"
    );
}

// ---- byte buffers (R5, ruling O5) ----

/// Runs `body` as `export async function f()` on `rt` and returns its JSON result.
async fn run_json(rt: &RuntimeHandle, body: &str) -> serde_json::Value {
    let name = format!("m{}", body.len());
    rt.load_module(&name, format!("export async function f(){{ {body} }}"))
        .await
        .unwrap();
    let out = rt.call(&name, "f", "[]".into()).await.unwrap();
    assert!(out.bufs.is_empty());
    serde_json::from_str(&out.json).unwrap()
}

#[tokio::test]
async fn host_call_carries_buffers() {
    let seen = Arc::new(Mutex::new(None::<Message>));
    let seen2 = seen.clone();
    let reverse: HostFn = Arc::new(move |m: Message| {
        *seen2.lock().unwrap() = Some(m.clone());
        let mut bufs = m.bufs;
        bufs.reverse();
        let json = m.json;
        async move { Ok(Message { json, bufs }) }.boxed()
    });
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("echo", reverse)])).unwrap();
    let v = run_json(
        &rt,
        r#"const u8 = new Uint8Array(256);
           for (let i = 0; i < 256; i++) u8[i] = i;
           const [json, bufs] = await __host.echo('{"a":{"$buf":0},"b":[{"$buf":1}]}', [u8, u8.subarray(1, 3)]);
           return { json, n: bufs.length, u8: bufs.every(b => b instanceof Uint8Array),
                    b0: Array.from(bufs[0]), b1len: bufs[1].length, b1: bufs[1].every((x, i) => x === i) };"#,
    )
    .await;
    assert_eq!(
        v,
        json!({"json": r#"{"a":{"$buf":0},"b":[{"$buf":1}]}"#, "n": 2, "u8": true,
               "b0": [1, 2], "b1len": 256, "b1": true})
    );
    let m = seen.lock().unwrap().clone().unwrap();
    assert_eq!(m.json, r#"{"a":{"$buf":0},"b":[{"$buf":1}]}"#);
    assert_eq!(m.bufs, vec![(0..=255).collect::<Vec<u8>>(), vec![1, 2]]);
}

#[tokio::test]
async fn host_call_refuses_non_byte_buffers() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("echo", echo())])).unwrap();
    let v = run_json(
        &rt,
        r#"try { await __host.echo("null", [new ArrayBuffer(1)]); return "no-throw" }
           catch (e) { return e instanceof TypeError }"#,
    )
    .await;
    assert_eq!(v, json!(true));
}

#[test]
fn buffer_tag_edge_cases_rust() {
    let mut b = Bufs::new(vec![vec![7]]);
    assert_eq!(b.take(&json!({"$buf": 5})), None);
    assert_eq!(b.take(&json!({"$buf": 0, "x": 1})), None);
    assert_eq!(b.take(&json!({"$buf": "0"})), None);
    assert_eq!(b.take(&json!({"$buf": -1})), None);
    assert_eq!(b.take(&json!({"$buf": 0.5})), None);
    assert_eq!(b.take(&json!({"$buf": 0})), Some(vec![7]));
    assert_eq!(b.take(&json!({"$buf": 0})), None);
    assert_eq!(b.attach(vec![1]), Ok(json!({"$buf": 0})));
    assert_eq!(b.attach(vec![2]), Ok(json!({"$buf": 1})));
    assert_eq!(b.into_outbound(), vec![vec![1], vec![2]]);
}

#[tokio::test]
async fn buffer_tag_edge_cases_js() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function f(...xs){ return xs.map(x => x instanceof Uint8Array ? Array.from(x) : x) }"#.into(),
    )
    .await
    .unwrap();
    let out = rt
        .call(
            "m",
            "f",
            Message {
                json: r#"[{"$buf":5},{"$buf":0,"x":1},{"$buf":"0"},{"$buf":0},{"$buf":0}]"#.into(),
                bufs: vec![vec![7]],
            },
        )
        .await
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(
        v,
        json!([{"$buf": 5}, {"$buf": 0, "x": 1}, {"$buf": "0"}, [7], {"$buf": 0}])
    );
}

#[tokio::test]
async fn call_bytes_capped() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let count: HostFn = Arc::new(move |m: Message| {
        c.fetch_add(1, Ordering::SeqCst);
        let n = m.bufs.iter().map(Vec::len).sum::<usize>();
        async move { Ok(Message::json(n.to_string())) }.boxed()
    });
    let big: HostFn = Arc::new(|m: Message| {
        let n: usize = m.json.parse().unwrap();
        async move {
            Ok(Message {
                json: "null".into(),
                bufs: vec![vec![1; n]],
            })
        }
        .boxed()
    });
    let rt = RuntimeHandle::spawn(
        RuntimeLimits::default(),
        host(vec![("count", count), ("big", big)]),
    )
    .unwrap();
    let max = MAX_CALL_BYTES;
    let v = run_json(
        &rt,
        &format!(
            r#"const msg = async (p) => {{ try {{ await p; return "ok" }} catch (e) {{ return e.message }} }};
               const over = await msg(__host.count("null", [new Uint8Array({max}), new Uint8Array(1)]));
               const after = await __host.count("null", [new Uint8Array(1)]);
               const [n] = await __host.count("null", [new Uint8Array({max})]);
               const back = await msg(__host.big("{max}"));
               const backOver = await msg(__host.big("{over}"));
               return {{ over, after: after[0], n, back, backOver }};"#,
            over = max + 1
        ),
    )
    .await;
    assert!(
        v["over"].as_str().unwrap().starts_with("LimitExceeded:"),
        "{v}"
    );
    // The refused call never reached the host function.
    assert_eq!(v["after"], json!("1"));
    assert_eq!(v["n"], json!(max.to_string()));
    assert_eq!(v["back"], json!("ok"));
    assert!(
        v["backOver"]
            .as_str()
            .unwrap()
            .starts_with("LimitExceeded:"),
        "{v}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn result_buffers_count_against_heap() {
    let big: HostFn = Arc::new(|_m: Message| {
        async move {
            Ok(Message {
                json: "null".into(),
                bufs: vec![vec![1; 24 << 20]],
            })
        }
        .boxed()
    });
    let limits = RuntimeLimits {
        heap_bytes: 16 << 20,
        ..RuntimeLimits::default()
    };
    let rt = RuntimeHandle::spawn(limits, host(vec![("big", big)])).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){ globalThis.keep = await __host.big("null"); return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let err = rt.call("m", "f", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::HeapExhausted);
}

#[tokio::test]
async fn call_args_and_results_carry_buffers() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module("m", "export const tail = b => b.subarray(1)".into())
        .await
        .unwrap();
    let out = rt
        .call(
            "m",
            "tail",
            Message {
                json: r#"[{"$buf":0}]"#.into(),
                bufs: vec![vec![1, 2, 3]],
            },
        )
        .await
        .unwrap();
    assert_eq!(out.json, r#"{"$buf":0}"#);
    assert_eq!(out.bufs, vec![vec![2, 3]]);
}

#[tokio::test]
async fn json_host_fn_refuses_buffers() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("echo", echo())])).unwrap();
    let v = run_json(
        &rt,
        r#"try { await __host.echo("null", [new Uint8Array(1)]); return "no-throw" }
           catch (e) { return e.message }"#,
    )
    .await;
    assert!(v.as_str().unwrap().starts_with("BadHandle:"), "{v}");
}

/// JS picks the buffer list's `length`; it never sizes an allocation, and more than
/// `MAX_CALL_BUFS` buffers are refused before any is read (fix round 1, Important 1).
#[tokio::test]
async fn huge_buffer_list_refused() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let count: HostFn = Arc::new(move |m: Message| {
        c.fetch_add(1, Ordering::SeqCst);
        let n = m.bufs.len();
        async move { Ok(Message::json(n.to_string())) }.boxed()
    });
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("count", count)])).unwrap();
    let v = run_json(
        &rt,
        &format!(
            r#"const msg = async (f) => {{ try {{ await f(); return "ok" }} catch (e) {{ return e.message }} }};
               const sparse = (n) => {{ const a = []; a.length = n; return a }};
               const many = (n) => Array.from({{ length: n }}, () => new Uint8Array(1));
               return {{
                 int: await msg(() => __host.count("null", sparse(2147483647))),
                 big: await msg(() => __host.count("null", sparse(4294967295))),
                 over: await msg(() => __host.count("null", many({max} + 1))),
                 at: (await __host.count("null", many({max})))[0],
               }};"#,
            max = MAX_CALL_BUFS
        ),
    )
    .await;
    for k in ["int", "big", "over"] {
        assert!(
            v[k].as_str().unwrap().starts_with("LimitExceeded:"),
            "{k}: {v}"
        );
    }
    assert_eq!(v["at"], json!(MAX_CALL_BUFS.to_string()));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// Each reference to a buffer in a call result is a copy, so the total is capped as it is
/// built (fix round 1, Important 2).
#[tokio::test]
async fn call_result_buffers_capped() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"const b = new Uint8Array(16 << 20);
           export const two = () => [b, b];
           export const three = () => [b, b, new Uint8Array(1)];
           export const many = () => Array(10000).fill(new Uint8Array(32 << 20));"#
            .into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "two", "[]".into()).await.unwrap();
    assert_eq!(out.buf_bytes(), MAX_CALL_BYTES);
    for export in ["three", "many"] {
        let err = rt.call("m", export, "[]".into()).await.unwrap_err();
        assert!(
            matches!(&err, RuntimeError::Js(m) if m.contains("LimitExceeded:")),
            "{export}: {err:?}"
        );
    }
}

/// A test [`ModuleSource`]: `resolve` maps `(base, name)` pairs, `load` returns sources by
/// name; anything else is refused. Loading `agent` is refused: QuickJS must reuse the loaded one.
struct MapModules {
    resolve: HashMap<(String, String), String>,
    sources: HashMap<String, String>,
}

impl MapModules {
    fn new(resolve: &[((&str, &str), &str)], sources: &[(&str, &str)]) -> Arc<Self> {
        Arc::new(Self {
            resolve: resolve
                .iter()
                .map(|((b, n), to)| ((b.to_string(), n.to_string()), to.to_string()))
                .collect(),
            sources: sources
                .iter()
                .map(|(n, s)| (n.to_string(), s.to_string()))
                .collect(),
        })
    }
}

impl ModuleSource for MapModules {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        self.resolve
            .get(&(base.to_string(), name.to_string()))
            .cloned()
            .ok_or_else(|| format!("map refuses {name} from {base}"))
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        if name == "agent" {
            return Err("the loaded agent module must be reused".into());
        }
        self.sources
            .get(name)
            .cloned()
            .map(ModuleCode::Source)
            .ok_or_else(|| format!("map has no source for {name}"))
    }
}

#[tokio::test]
async fn imports_resolve_through_the_source() {
    let modules = MapModules::new(&[(("a", "./b"), "b")], &[("b", "export const x = 1;")]);
    let rt = RuntimeHandle::spawn_with_modules(RuntimeLimits::default(), HashMap::new(), modules)
        .unwrap();
    rt.load_module(
        "a",
        r#"import { x } from "./b"; export function f() { return x; }"#.into(),
    )
    .await
    .unwrap();
    assert_eq!(rt.call("a", "f", "[]".into()).await.unwrap().json, "1");
}

#[tokio::test]
async fn refusal_text_reaches_js() {
    let modules = MapModules::new(&[], &[]);
    let rt = RuntimeHandle::spawn_with_modules(RuntimeLimits::default(), HashMap::new(), modules)
        .unwrap();
    let err = rt
        .load_module(
            "a",
            r#"import { x } from "./b"; export const y = x;"#.into(),
        )
        .await
        .unwrap_err();
    match err {
        RuntimeError::Js(text) => assert!(text.contains("map refuses ./b from a"), "{text}"),
        other => panic!("expected a Js error, got {other:?}"),
    }
    // A refused load does not poison the runtime.
    rt.load_module("ok", "export const z = 2;".into())
        .await
        .unwrap();
}

/// Returning an object encodes it with a replacer that asks whether each value is a buffer;
/// asking must not leave an error pending that the next caught error would report instead
/// (plan 2a Task 7: the second extension's load showed `ArrayBuffer object expected`).
#[tokio::test]
async fn returned_object_leaves_no_pending_error() {
    let modules = MapModules::new(&[(("a", "./b"), "b")], &[("b", "export const x = 1;")]);
    let rt = RuntimeHandle::spawn_with_modules(RuntimeLimits::default(), HashMap::new(), modules)
        .unwrap();
    rt.load_module(
        "m",
        "export function f() { return { tools: [\"a\"] }; }".into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "f", "[]".into()).await.unwrap();
    assert_eq!(out.json, r#"{"tools":["a"]}"#);
    rt.load_module(
        "a",
        r#"import { x } from "./b"; export const y = x;"#.into(),
    )
    .await
    .unwrap();
    let err = rt
        .load_module("bad", "throw new Error(\"its own error\");".into())
        .await
        .unwrap_err();
    assert_eq!(err, RuntimeError::Js("Error: its own error".into()));
}

#[tokio::test]
async fn loaded_module_is_reused() {
    let modules = MapModules::new(&[(("c", "agent"), "agent")], &[]);
    let rt = RuntimeHandle::spawn_with_modules(RuntimeLimits::default(), HashMap::new(), modules)
        .unwrap();
    rt.load_module(
        "agent",
        "export const counter = { n: 0 }; export function bump() { counter.n += 1; }".into(),
    )
    .await
    .unwrap();
    rt.load_module(
        "c",
        r#"import { counter } from "agent"; export function read() { return counter.n; }"#.into(),
    )
    .await
    .unwrap();
    rt.call("agent", "bump", "[]".into()).await.unwrap();
    assert_eq!(rt.call("c", "read", "[]".into()).await.unwrap().json, "1");
}

#[tokio::test]
async fn no_modules_refuses_imports() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    let err = rt
        .load_module(
            "a",
            r#"import { x } from "./b"; export const y = x;"#.into(),
        )
        .await
        .unwrap_err();
    match err {
        RuntimeError::Js(text) => {
            assert!(text.contains("imports are not available"), "{text}")
        }
        other => panic!("expected a Js error, got {other:?}"),
    }
}

/// `NoModules` allows only the test hooks' own probe modules to import core modules by name.
#[test]
fn no_modules_core_imports() {
    let m = NoModules;
    let hooks = cfg!(feature = "test-hooks");
    assert_eq!(m.resolve("pidroid-debug-eval-7", "agent").is_ok(), hooks);
    assert_eq!(
        m.resolve("pidroid-debug-eval-7", "pidroid-debug-host")
            .is_ok(),
        hooks
    );
    assert_eq!(
        m.resolve("pidroid-debug-shown-probe", "pidroid-debug-host")
            .is_ok(),
        hooks
    );
    assert!(m.resolve("pidroid-debug-shown-probe", "agent").is_err());
    for base in [
        "ext:x@1/index.js",
        "install:x",
        "pidroid:fs@1",
        "<input>",
        "null",
        "",
        "agent",
        "probe",
        "pidroid-debug-eval-",
        "pidroid-debug-eval-1x",
        "pidroid-debug-shown-",
        "pidroid-host-check",
    ] {
        for name in ["agent", "pidroid-debug-host", "pidroid-host-check"] {
            assert!(m.resolve(base, name).is_err(), "{base} -> {name}");
        }
    }
    assert!(m.resolve("pidroid-debug-eval-7", "./b").is_err());
    assert!(m.load("agent").is_err());
}

/// The JS side of the allow-list: code compiled by `eval` or `new Function` (base `<input>`),
/// an extension module and the bundle itself cannot import `agent`; a `debug_eval` probe can
/// (test hooks only).
#[tokio::test]
async fn no_modules_refuses_agent_to_eval_function_extension_and_bundle() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    let attempts = r#"
        async function attempt(f) {
          try { await f(); return "loaded"; } catch (e) { return String(e); }
        }
        export async function viaEval() { return attempt(() => (0, eval)('import("agent")')); }
        export async function viaFunction() {
          return attempt(() => new Function('return import("agent")')());
        }
        export async function direct() { return attempt(() => import("agent")); }
        export async function nul() { return attempt(() => import("agent\u0000x")); }
    "#;
    rt.load_module("agent", format!("export const n = 1;\n{attempts}"))
        .await
        .unwrap();
    rt.load_module("ext:x@1/index.js", attempts.to_string())
        .await
        .unwrap();
    rt.load_module("pidroid-debug-eval-0", attempts.to_string())
        .await
        .unwrap();
    let run = |module: &'static str, export: &'static str| {
        let rt = rt.clone();
        async move {
            let out = rt.call(module, export, "[]".into()).await.unwrap().json;
            serde_json::from_str::<String>(&out).unwrap()
        }
    };
    for module in ["ext:x@1/index.js", "agent", "pidroid-debug-eval-0"] {
        for export in ["viaEval", "viaFunction"] {
            let out = run(module, export).await;
            assert!(
                out.contains("imports are not available"),
                "{module} {export}: {out}"
            );
        }
    }
    for module in ["ext:x@1/index.js", "agent"] {
        for export in ["direct", "nul"] {
            let out = run(module, export).await;
            assert!(
                out.contains("imports are not available"),
                "{module} {export}: {out}"
            );
        }
    }
    let probe = run("pidroid-debug-eval-0", "direct").await;
    if cfg!(feature = "test-hooks") {
        assert_eq!(probe, "loaded");
    } else {
        assert!(probe.contains("imports are not available"), "{probe}");
    }
}

/// Import attributes are refused before the source is asked.
#[tokio::test]
async fn import_attributes_are_refused() {
    let modules = MapModules::new(&[(("a", "./b"), "b")], &[("b", "export default 1;")]);
    let rt = RuntimeHandle::spawn_with_modules(RuntimeLimits::default(), HashMap::new(), modules)
        .unwrap();
    let err = rt
        .load_module(
            "a",
            r#"import x from "./b" with { type: "json" }; export const y = x;"#.into(),
        )
        .await
        .unwrap_err();
    match err {
        RuntimeError::Js(text) => {
            assert!(
                text.contains("import attributes are not supported"),
                "{text}"
            )
        }
        other => panic!("expected a Js error, got {other:?}"),
    }
}

/// A panicking source throws "module source failed"; the process and the runtime survive.
#[tokio::test]
async fn panicking_source_throws() {
    struct Panics;
    impl ModuleSource for Panics {
        fn resolve(&self, _base: &str, _name: &str) -> Result<String, String> {
            panic!("resolve panics");
        }
        fn load(&self, _name: &str) -> Result<ModuleCode, String> {
            panic!("load panics");
        }
    }
    let rt = RuntimeHandle::spawn_with_modules(
        RuntimeLimits::default(),
        HashMap::new(),
        Arc::new(Panics),
    )
    .unwrap();
    let err = rt
        .load_module(
            "a",
            r#"import { x } from "./b"; export const y = x;"#.into(),
        )
        .await
        .unwrap_err();
    match err {
        RuntimeError::Js(text) => assert!(text.contains("module source failed"), "{text}"),
        other => panic!("expected a Js error, got {other:?}"),
    }
    rt.load_module("ok", "export const z = 2;".into())
        .await
        .unwrap();
}
