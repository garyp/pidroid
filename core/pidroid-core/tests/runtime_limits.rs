use std::collections::HashMap;
#[cfg(feature = "test-hooks")]
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Arc;
#[cfg(feature = "test-hooks")]
use std::sync::Mutex;
use std::time::Duration;

use futures::FutureExt;
use pidroid_core::runtime::{json_host_fn, HostFn, RuntimeError, RuntimeHandle, RuntimeLimits};
#[cfg(feature = "test-hooks")]
use pidroid_core::runtime::{AgentRuntime, Trust};

use crate::common;

use common::gate::{eventually, Gate};

const MIB: usize = 1024 * 1024;

/// Fails the test instead of hanging when a limit does not fire.
async fn within<T>(fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .expect("runtime limit did not fire within 5 s")
}

fn limits(heap_bytes: usize, cpu_slice_ms: u64) -> RuntimeLimits {
    RuntimeLimits {
        heap_bytes,
        cpu_slice: Duration::from_millis(cpu_slice_ms),
        trusted_load_slice: RuntimeLimits::default().trusted_load_slice,
    }
}

/// A host function `record(json)` that pushes its (numeric) argument to the returned list
/// synchronously, when JS calls it. Readings taken by a loop that later trips the watchdog
/// survive the poisoned runtime here (ruling P3).
#[cfg(feature = "test-hooks")]
fn recorder() -> (HostFn, Arc<Mutex<Vec<f64>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let f: HostFn = json_host_fn(move |json: String| {
        s.lock().unwrap().push(json.parse::<f64>().unwrap());
        async { Ok("null".to_string()) }.boxed()
    });
    (f, seen)
}

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn busy_loop_interrupted() {
    // The loop reports the actor thread's CPU clock every 5 ms of CPU; the last report is the
    // last reading before the trip.
    let (record, seen) = recorder();
    let host = HashMap::from([("record".to_string(), record)]);
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), host).unwrap();
    rt.load_module(
        "m",
        r#"export function spin(){
             let last = __test_cpu_ms();
             __host.record(String(last));
             while (true) {
               const t = __test_cpu_ms();
               if (t - last >= 5) { last = t; __host.record(String(t)); }
             }
           }"#
        .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "spin", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    let seen = seen.lock().unwrap().clone();
    let burned = seen.last().unwrap() - seen.first().unwrap();
    assert!(
        (150.0..1200.0).contains(&burned),
        "tripped after {burned} ms of thread CPU (slice 200 ms)"
    );
}

#[tokio::test]
async fn busy_loop_cannot_catch_interrupt() {
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        "export async function spin(){ for(;;){ try { while(true){} } catch(e) {} } }".into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "spin", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
}

/// A thrown value that reads like QuickJS's interrupt is no CPU limit: limits are classified by
/// the runtime's state, not by text JS controls. An `InternalError` JS constructs is uncatchable,
/// as the engine's own are, so throwing one discards the runtime.
#[tokio::test]
async fn forged_interrupt_text_is_not_a_limit() {
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function forge(){ throw "InternalError: interrupted" }
           export function forge2(){ throw new InternalError("interrupted") }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "forge", "[]".into()))
        .await
        .unwrap_err();
    assert!(matches!(err, RuntimeError::Js(_)), "{err:?}");
    let ok = within(rt.call("m", "ok", "[]".into())).await.unwrap();
    assert_eq!(ok.json, "1");
    let err = within(rt.call("m", "forge2", "[]".into()))
        .await
        .unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

/// Many small objects fill the heap until even QuickJS's "out of memory" error cannot be
/// allocated (it throws `null`), and the heap is freed again before the call ends.
#[tokio::test]
async fn oom_without_room_for_the_error_is_heap_exhausted() {
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        "export function grow(){ const a = []; for (;;) a.push(new Array(1e6)); }".into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "grow", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::HeapExhausted);
}

/// A refusal JS caught (the heap freed again) does not make a later, unrelated error the
/// heap's: neither one thrown afterwards nor one thrown while the refusal happens elsewhere.
#[tokio::test]
async fn caught_refusal_then_unrelated_throw_stays_js() {
    let gate = Gate::closed();
    let host = HashMap::from([("sleep".to_string(), gate.host_fn())]);
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), host).unwrap();
    rt.load_module(
        "m",
        r#"export function grow(){
             let a = [];
             try { for (;;) a.push(new Array(1e6)); } catch (e) { a = null; return "caught"; }
           }
           export function fail(){ throw new Error("unrelated"); }
           export async function later(){ await __host.sleep("null"); throw new Error("unrelated"); }"#
            .into(),
    )
    .await
    .unwrap();
    // Concurrent: `later` is waiting on its host call while `grow` hits the cap.
    let later = rt.call("m", "later", "[]".into());
    let grow = async {
        gate.entered().await;
        let grown = rt.call("m", "grow", "[]".into()).await;
        gate.release();
        grown
    };
    let (later, grow) = within(async { tokio::join!(later, grow) }).await;
    assert_eq!(grow.unwrap().json, r#""caught""#);
    assert!(
        matches!(&later, Err(RuntimeError::Js(e)) if e.contains("unrelated")),
        "{later:?}"
    );
    // Afterwards.
    let err = within(rt.call("m", "fail", "[]".into())).await.unwrap_err();
    assert!(
        matches!(&err, RuntimeError::Js(e) if e.contains("unrelated")),
        "{err:?}"
    );
}

/// A call cut off by `shutdown` while its JS runs synchronously is `Poisoned`, not a CPU
/// limit: the runtime hit none.
#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn shutdown_during_sync_js_is_poisoned() {
    let started = Gate::open();
    let host = HashMap::from([("started".to_string(), started.host_fn())]);
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 3000), host).unwrap();
    rt.load_module(
        "m",
        r#"export function busy(){ __host.started("null"); while (true) {} }"#.into(),
    )
    .await
    .unwrap();
    let call = rt.call("m", "busy", "[]".into());
    let stop = async {
        started.entered().await;
        rt.shutdown().await;
    };
    let (res, ()) = within(async { tokio::join!(call, stop) }).await;
    assert_eq!(res, Err(RuntimeError::Poisoned));
    assert_eq!(AgentRuntime::limit_culprit(&rt), None);
}

#[tokio::test]
async fn heap_growth_capped() {
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function grow(){
             const keep = [];
             for (let i = 0; ; i++) keep.push(String(i).padEnd(1024 * 1024, "x"));
           }"#
        .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "grow", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::HeapExhausted);
    // The test process is still alive and the runtime refuses further work.
    let err = rt.call("m", "grow", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

#[tokio::test]
async fn host_wait_not_counted() {
    let sleep: HostFn = json_host_fn(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(s)
        }
        .boxed()
    });
    let host = HashMap::from([("sleep".to_string(), sleep)]);
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), host).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){ return (await __host.sleep('"ok"'))[0] }"#.into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "f", "[]".into()).await.unwrap();
    assert_eq!(out.json, r#""\"ok\"""#);
}

#[tokio::test]
async fn poisoned_after_limit() {
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        "export function spin(){ while(true){} }\nexport function ok(){ return 1 }".into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "spin", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
    let err = rt
        .load_module("n", "export const x = 1".into())
        .await
        .unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

#[tokio::test]
async fn in_flight_call_poisoned_by_limit() {
    // A call parked on a host promise must not resume JS after another call hit the limit.
    let gate = Gate::closed();
    let host = HashMap::from([("sleep".to_string(), gate.host_fn())]);
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), host).unwrap();
    rt.load_module(
        "m",
        r#"export async function wait(){ await __host.sleep("null"); return "resumed" }
           export function spin(){ while(true){} }"#
            .into(),
    )
    .await
    .unwrap();
    let wait = rt.call("m", "wait", "[]".into());
    let spin = async {
        gate.entered().await;
        let spun = within(rt.call("m", "spin", "[]".into())).await;
        // The host promise settles only now, after the limit.
        gate.release();
        spun
    };
    let (wait, spin) = within(async { tokio::join!(wait, spin) }).await;
    assert_eq!(spin.unwrap_err(), RuntimeError::CpuBudgetExceeded);
    assert_eq!(wait.unwrap_err(), RuntimeError::Poisoned);
}

#[tokio::test]
async fn actor_death_is_poisoned() {
    // A panicking host function takes the actor's call task down with it.
    let default_hook: Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync> =
        Arc::from(std::panic::take_hook());
    let chained = default_hook.clone();
    std::panic::set_hook(Box::new(move |info| {
        if info.payload().downcast_ref::<&str>() != Some(&"deliberate test panic") {
            chained(info);
        }
    }));
    let boom: HostFn = json_host_fn(
        |_s: String| -> futures::future::Ready<Result<String, String>> {
            panic!("deliberate test panic")
        },
    );
    let host = HashMap::from([("boom".to_string(), boom)]);
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
    rt.load_module(
        "m",
        "export function f(){ return __host.boom('null') }\nexport function ok(){ return 1 }"
            .into(),
    )
    .await
    .unwrap();
    let err = rt.call("m", "f", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
    std::panic::set_hook(Box::new(move |info| default_hook(info)));
}

#[tokio::test]
async fn detached_busy_job_poisons() {
    // The busy loop is a promise job run by the drive future after a host promise resolves,
    // not part of any command's result (the same path Task 4's timer callbacks take).
    let sleep: HostFn = json_host_fn(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            Ok(s)
        }
        .boxed()
    });
    let host = HashMap::from([("sleep".to_string(), sleep)]);
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), host).unwrap();
    rt.load_module(
        "m",
        r#"export function start(){ __host.sleep("null").then(() => { while(true){} }); return 1 }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    assert_eq!(rt.call("m", "start", "[]".into()).await.unwrap().json, "1");
    // The trip happens in no command; the first command to observe it reports it.
    let err = eventually("the busy job's trip", || async {
        rt.call("m", "ok", "[]".into()).await.err()
    })
    .await;
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

#[tokio::test]
async fn caught_oom_poisons() {
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function grow(){
             globalThis.keep = [];
             try {
               for (let i = 0; ; i++) keep.push(String(i).padEnd(1024 * 1024, "x"));
             } catch (e) { return "caught" }
           }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "grow", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::HeapExhausted);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn flush_shares_the_command_slice() {
    // A sync call spends most of its slice (250 of 300 ms of thread CPU), then queues a busy
    // microtask. The post-command flush continues the same turn of JS, so the microtask must
    // trip at about one slice from the call's start, not get a fresh slice of its own. The
    // flush's limit error replaces the call's `Ok` result, and the runtime is poisoned
    // afterwards. Both loops report the thread CPU clock every 5 ms (ruling P3).
    let (record, seen) = recorder();
    let host = HashMap::from([("record".to_string(), record)]);
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 300), host).unwrap();
    rt.load_module(
        "m",
        r#"let last;
           function tick(){
             const t = __test_cpu_ms();
             if (t - last >= 5) { last = t; __host.record(String(t)); }
             return t;
           }
           export function f(){
             const t0 = last = __test_cpu_ms();
             __host.record(String(t0));
             while (tick() - t0 < 250) {}
             queueMicrotask(() => { while(true){ tick() } });
             return 1;
           }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "f", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    let seen = seen.lock().unwrap().clone();
    let burned = seen.last().unwrap() - seen.first().unwrap();
    // With a fresh slice for the flush this would be at least 250 + 300 ms.
    assert!(
        (250.0..450.0).contains(&burned),
        "tripped after {burned} ms of thread CPU"
    );
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

/// JS that burns `ms` of the actor thread's CPU.
#[cfg(feature = "test-hooks")]
fn burn_js(ms: u32) -> String {
    format!("{{ const t = __test_cpu_ms(); while (__test_cpu_ms() - t < {ms}) {{}} }}")
}

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn bundled_load_gets_trusted_slice() {
    let lim = RuntimeLimits {
        cpu_slice: Duration::from_millis(100),
        trusted_load_slice: Duration::from_secs(5),
        ..RuntimeLimits::default()
    };
    let source = format!("{}\nexport const done = 1;", burn_js(1000));
    let rt = RuntimeHandle::spawn(lim, HashMap::new()).unwrap();
    within(AgentRuntime::load_module(
        &rt,
        "m",
        source.clone(),
        Trust::Bundled,
    ))
    .await
    .expect("a bundled load gets the trusted slice");
    let rt = RuntimeHandle::spawn(lim, HashMap::new()).unwrap();
    let err = within(AgentRuntime::load_module(
        &rt,
        "m",
        source,
        Trust::Untrusted,
    ))
    .await
    .unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
}

/// A runtime with a 100 ms slice whose `sleep` host function resolves after 200 ms and whose
/// `count` host function counts its calls.
#[cfg(feature = "test-hooks")]
fn sleep_and_count() -> (RuntimeHandle, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let count: HostFn = json_host_fn(move |_s: String| {
        c.fetch_add(1, AtomicOrdering::SeqCst);
        async { Ok("null".to_string()) }.boxed()
    });
    let sleep: HostFn = json_host_fn(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok(s)
        }
        .boxed()
    });
    let host = HashMap::from([("sleep".to_string(), sleep), ("count".to_string(), count)]);
    (
        RuntimeHandle::spawn(limits(256 * MIB, 100), host).unwrap(),
        calls,
    )
}

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn no_host_call_after_trip() {
    // A timer callback burns CPU without end while a host call is pending, and trips the
    // slice. Past that point the awaiting JS must not resume (its `catch` and `finally` are
    // skipped), and no host function may run.
    let (rt, calls) = sleep_and_count();
    rt.load_module(
        "m",
        r#"export async function guarded(){
             setTimeout(() => { for (;;) __test_cpu_ms() }, 0);
             try { await __host.sleep("null") } catch (e) { __host.count("null") }
             finally { __host.count("null") }
             __host.count("null");
             return 1;
           }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let run = within(rt.call("m", "guarded", "[]".into())).await;
    assert_eq!(run, Err(RuntimeError::CpuBudgetExceeded));
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
    assert_eq!(
        rt.call("m", "ok", "[]".into()).await,
        Err(RuntimeError::Poisoned)
    );

    // The same with the host call settled through `.then` handlers, which run as promise jobs
    // in no command: they may run, but every host call they make is refused.
    let (rt, calls) = sleep_and_count();
    rt.load_module(
        "m",
        r#"export function handled(){
             setTimeout(() => { for (;;) __test_cpu_ms() }, 0);
             __host.sleep("null").then(
               () => __host.count("null"),
               () => { __host.count("null"); for (;;) __host.count("null") });
             return 1;
           }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    assert_eq!(rt.call("m", "handled", "[]".into()).await, Ok("1".into()));
    let err = eventually("the timer's trip", || async {
        rt.call("m", "ok", "[]".into()).await.err()
    })
    .await;
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

#[tokio::test]
async fn busy_continuation_reports_limit() {
    // The trip happens in the promise job that resumes the call after `await`: QuickJS ends
    // the async function without settling its promise, so the call must still end, with the
    // limit error.
    let sleep: HostFn = json_host_fn(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            Ok(s)
        }
        .boxed()
    });
    let host = HashMap::from([("sleep".to_string(), sleep)]);
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), host).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){ await __host.sleep("null"); while(true){} }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "f", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

/// Plan 2a Task 7 fix round 1: a limit trip names the installed extension (`ext:<name>@<ver>/…`
/// module) whose code was on the stack, wherever the trip happened; otherwise none.
#[tokio::test]
async fn limit_trips_name_the_extension_on_the_stack() {
    use pidroid_core::runtime::AgentRuntime as _;
    // Spinning in an extension's own function.
    let rt = RuntimeHandle::spawn(limits(64 * MIB, 100), HashMap::new()).unwrap();
    rt.load_module(
        "ext:spin@1.0.0/index.ts",
        "export function spin() { for (;;) {} }".into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("ext:spin@1.0.0/index.ts", "spin", "[]".into())).await;
    assert_eq!(err.unwrap_err(), RuntimeError::CpuBudgetExceeded);
    assert_eq!(rt.limit_culprit(), Some(Some("spin@1.0.0".to_string())));

    // A timer set by one extension's load fires while another one loads: the timer's
    // extension is named, not the one loading. `eval` frames (`<input>`) are passed over.
    let rt = RuntimeHandle::spawn(limits(64 * MIB, 100), HashMap::new()).unwrap();
    rt.load_module(
        "ext:aaa@1.0.0/index.ts",
        "setTimeout(() => eval('for (;;) {}'), 0); export const a = 1;".into(),
    )
    .await
    .unwrap();
    let res = within(rt.load_module(
        "ext:bbb@1.0.0/index.ts",
        "await new Promise(r => setTimeout(r, 50)); export const b = 1;".into(),
    ))
    .await;
    assert!(res.is_err(), "{res:?}");
    assert_eq!(rt.limit_culprit(), Some(Some("aaa@1.0.0".to_string())));

    // Allocating past the cap in an extension's code.
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    let res = within(rt.load_module(
        "ext:bomb@1.0.0/index.ts",
        "const a = []; for (;;) a.push(new Array(1e5).fill(0));".into(),
    ))
    .await;
    assert_eq!(res.unwrap_err(), RuntimeError::HeapExhausted);
    assert_eq!(rt.limit_culprit(), Some(Some("bomb@1.0.0".to_string())));

    // No extension code on the stack: a trip, unattributed. No trip: nothing.
    let rt = RuntimeHandle::spawn(limits(64 * MIB, 100), HashMap::new()).unwrap();
    assert_eq!(rt.limit_culprit(), None);
    let res = within(rt.load_module("plain", "for (;;) {}".into())).await;
    assert_eq!(res.unwrap_err(), RuntimeError::CpuBudgetExceeded);
    assert_eq!(rt.limit_culprit(), Some(None));
}

/// A refused allocation usually ends the script: the JS `catch` around it does not run, before
/// the first `await` and after it alike, and the runtime is discarded.
#[tokio::test]
async fn out_of_memory_usually_skips_catch() {
    for body in [
        "try { new ArrayBuffer(1 << 30); } catch (e) { return 'caught'; }",
        "new ArrayBuffer(1 << 30);",
        "await null; new ArrayBuffer(1 << 30);",
        "try { await null; new ArrayBuffer(1 << 30); } catch (e) { return 'caught'; }",
    ] {
        let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
        let source =
            format!("export async function f(){{ const a = []; {body} }} export function ok(){{}}");
        rt.load_module("m", source).await.unwrap();
        let err = within(rt.call("m", "f", "[]".into())).await.unwrap_err();
        assert_eq!(err, RuntimeError::HeapExhausted, "{body}");
        let next = within(rt.call("m", "ok", "[]".into())).await;
        assert_eq!(next.unwrap_err(), RuntimeError::Poisoned, "{body}");
        within(rt.shutdown()).await;
    }
}

/// A module whose evaluation runs out of memory fails its load, at the top level and after a
/// top-level `await`.
#[tokio::test]
async fn out_of_memory_in_a_module_load_is_heap_exhausted() {
    for source in [
        "new ArrayBuffer(1 << 30);",
        "await null; new ArrayBuffer(1 << 30);",
    ] {
        let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
        let err = within(rt.load_module("m", source.into()))
            .await
            .unwrap_err();
        assert_eq!(err, RuntimeError::HeapExhausted, "{source}");
        within(rt.shutdown()).await;
    }
}

/// A detached chain that runs out of memory never settles what it would have settled, so the
/// runtime is discarded. The first command to observe it (here the one waiting on a host call)
/// reports `HeapExhausted`, whether the job ran in a command's flush or between commands.
#[tokio::test]
async fn detached_out_of_memory_ends_waiting_commands() {
    for start in [
        // The job runs in the flush after `bomb`.
        "Promise.resolve().then(() => { new ArrayBuffer(1 << 30); });",
        // A timer's callback runs between commands.
        "setTimeout(() => { new ArrayBuffer(1 << 30); }, 10);",
    ] {
        let gate = Gate::closed();
        let host = HashMap::from([("sleep".to_string(), gate.host_fn())]);
        let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), host).unwrap();
        let source = format!(
            "export async function wait(){{ await __host.sleep('null'); }}
             export function bomb(){{ {start} }}"
        );
        rt.load_module("m", source).await.unwrap();
        let wait = rt.call("m", "wait", "[]".into());
        let bomb = async {
            gate.entered().await;
            rt.call("m", "bomb", "[]".into()).await
        };
        let (wait, bomb) = within(async { tokio::join!(wait, bomb) }).await;
        // One of the two reports the limit, the other (if it had not finished) `Poisoned`.
        let errs: Vec<_> = [wait.err(), bomb.err()].into_iter().flatten().collect();
        assert!(
            errs.contains(&RuntimeError::HeapExhausted),
            "{start}: {errs:?}"
        );
        let next = within(rt.call("m", "bomb", "[]".into())).await;
        assert_eq!(next.unwrap_err(), RuntimeError::Poisoned, "{start}");
        within(rt.shutdown()).await;
    }
}

/// An `InternalError` of the engine other than a limit is uncatchable too: thrown in a job, it
/// leaves the command's promise pending for good, so the runtime is discarded.
#[tokio::test]
async fn uncatchable_engine_error_in_a_job_does_not_hang() {
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){
             await null;
             try { let s = "a".repeat(1024); for (let i = 0; i < 21; i++) s += s; }
             catch (e) { return String(e); }
             return "built";
           }"#
        .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "f", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

/// The same error before the first `await` skips `finally` as well, so it discards the runtime
/// the same way.
#[tokio::test]
async fn uncatchable_engine_error_in_a_call_discards_the_runtime() {
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function f(){
             let s = "a".repeat(1024); for (let i = 0; i < 21; i++) s += s;
           }
           export function g(){ return 1; }"#
            .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "f", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
    let err = within(rt.call("m", "g", "[]".into())).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

/// An extension's own error is not a heap limit, whatever its message says.
#[tokio::test]
async fn an_error_reading_out_of_memory_is_not_a_limit() {
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export async function f(){ throw new Error("out of memory: the server said so"); }
           export function g(){ return 1; }"#
            .into(),
    )
    .await
    .unwrap();
    let err = within(rt.call("m", "f", "[]".into())).await.unwrap_err();
    assert!(matches!(err, RuntimeError::Js(_)), "{err:?}");
    within(rt.call("m", "g", "[]".into())).await.unwrap();
}

/// A job that throws a catchable error (only a callback with no promise can) is logged: it
/// cancels no command, neither the one whose turn ran it nor one waiting meanwhile, in a call,
/// a module load or between commands.
#[tokio::test]
async fn a_throwing_job_does_not_fail_commands() {
    let gate = Gate::closed();
    let host = HashMap::from([("sleep".to_string(), gate.host_fn())]);
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), host).unwrap();
    // A registry's cleanup job is queued as soon as the unreferenced value is freed.
    let prelude = "const registry = new FinalizationRegistry(() => { throw new Error('boom'); });
                   const fail = () => registry.register({}, 0);";
    let load = format!("{prelude} fail(); await null; fail(); await null; export const x = 1;");
    within(rt.load_module("load", load)).await.unwrap();
    let source = format!(
        "{prelude}
         export async function wait(){{ await __host.sleep('null'); fail(); await null; return 1; }}
         export async function now(){{ fail(); await null; fail(); await null; return 2; }}
         export function later(){{ setTimeout(fail, 1); return 3; }}"
    );
    rt.load_module("m", source).await.unwrap();
    let wait = rt.call("m", "wait", "[]".into());
    let others = async {
        gate.entered().await;
        let now = rt.call("m", "now", "[]".into()).await;
        let later = rt.call("m", "later", "[]".into()).await;
        gate.release();
        (now, later)
    };
    let (wait, (now, later)) = within(async { tokio::join!(wait, others) }).await;
    assert_eq!(wait.unwrap().json, "1");
    assert_eq!(now.unwrap().json, "2");
    assert_eq!(later.unwrap().json, "3");
    assert_eq!(
        within(rt.call("m", "now", "[]".into())).await.unwrap().json,
        "2"
    );
}

/// Two refusals reach JS: a promise executor's rejects the promise, and QuickJS throws a
/// catchable `null` when it cannot allocate the error itself. With the memory freed, the
/// runtime carries on.
#[tokio::test]
async fn out_of_memory_a_script_can_still_catch() {
    let rt = RuntimeHandle::spawn(limits(32 * MIB, 2000), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export async function executor(){
             return await new Promise(() => { new ArrayBuffer(1 << 30); })
               .catch((e) => e.message);
           }
           export function tiny(){
             let a = null;
             try { for (;;) a = [a]; } catch (e) { a = null; return String(e); }
           }"#
        .into(),
    )
    .await
    .unwrap();
    let executor = within(rt.call("m", "executor", "[]".into())).await;
    assert_eq!(executor.unwrap().json, r#""out of memory""#);
    let tiny = within(rt.call("m", "tiny", "[]".into())).await;
    assert_eq!(tiny.unwrap().json, r#""null""#);
}

/// Cyclic garbage an earlier call left behind does not count against the cap. QuickJS runs its
/// collector when the heap passes 1.5 times what the last collection left, which can lie above
/// the cap, and it never collects because an allocation failed.
#[tokio::test]
async fn garbage_from_an_earlier_call_is_collected_before_the_cap() {
    // `hold(n)` keeps `n` MiB alive in reference cycles until it returns, so only the collector
    // frees them.
    let source = r#"export function hold(mib){
        const all = [];
        for (let i = 0; i < mib; i++) { const o = { buf: new ArrayBuffer(1 << 20) }; o.self = o; all.push(o); }
        return all.length;
    }"#;
    // Filling most of the heap, then filling it again; and filling it to within the sixteenth
    // that counts as "at the cap". The sizes are ones where the engine's own collection points
    // miss: its thresholds depend only on what was allocated.
    for (cap, calls) in [(40, [35, 25]), (40, [37, 1])] {
        let rt = RuntimeHandle::spawn(limits(cap * MIB, 2000), HashMap::new()).unwrap();
        rt.load_module("m", source.into()).await.unwrap();
        for mib in calls {
            let out = within(rt.call("m", "hold", format!("[{mib}]").into())).await;
            assert_eq!(
                out.map(|m| m.json),
                Ok(mib.to_string()),
                "cap {cap} {calls:?}"
            );
        }
    }
}
