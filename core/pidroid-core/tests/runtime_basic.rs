use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use pidroid_core::runtime::{HostFn, RuntimeHandle, RuntimeLimits};

fn host(fns: Vec<(&str, HostFn)>) -> HashMap<String, HostFn> {
    fns.into_iter().map(|(n, f)| (n.to_string(), f)).collect()
}

fn echo() -> HostFn {
    Arc::new(|s: String| async move { Ok(s) }.boxed())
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
    assert_eq!(out, r#"{"x":3}"#);
}

#[tokio::test]
async fn host_fn_roundtrip() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host(vec![("echo", echo())])).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){ return await __host.echo('{"$b64":"AP8="}') }"#.into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "f", "[]".into()).await.unwrap();
    let s: String = serde_json::from_str(&out).unwrap();
    assert_eq!(s, r#"{"$b64":"AP8="}"#);
}

#[tokio::test]
async fn concurrent_calls() {
    let sleep: HostFn = Arc::new(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(s)
        }
        .boxed()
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
    assert_eq!(slow_r, r#""slow""#);
    assert_eq!(fast_r, r#""fast""#);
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
    let fail: HostFn = Arc::new(|_s: String| async move { Err("SqlError: x".to_string()) }.boxed());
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
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"isError": true, "message": "SqlError: x"})
    );
}

#[tokio::test]
#[ignore = "needs the setTimeout shim from Task 4"]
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
    assert_eq!(rt.call("m", "check", "[]".into()).await.unwrap(), "true");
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
    let args = format!(r#"[{{"$b64":"AP8="}},{{"$bigint":"{n}"}}]"#);
    let out = rt.call("m", "f", args).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "isBytes": true, "bytes": [0, 255], "big": true,
            "out": {"$b64": "AQID"}, "outBig": {"$bigint": ((1u128 << 70) + 1).to_string()},
            "buf": {"$b64": "AAA="}
        })
    );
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
    let sleep: HostFn = Arc::new(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(s)
        }
        .boxed()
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
    assert_eq!(rt.call("m", "check", "[]".into()).await.unwrap(), "true");
}
