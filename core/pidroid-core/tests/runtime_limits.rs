use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use pidroid_core::runtime::{HostFn, RuntimeError, RuntimeHandle, RuntimeLimits};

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
    }
}

#[tokio::test]
async fn busy_loop_interrupted() {
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 200), HashMap::new()).unwrap();
    rt.load_module("m", "export function spin(){ while(true){} }".into())
        .await
        .unwrap();
    let start = Instant::now();
    let err = within(rt.call("m", "spin", "[]".into())).await.unwrap_err();
    let took = start.elapsed();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    assert!(took < Duration::from_secs(1), "interrupt took {took:?}");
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
    let sleep: HostFn = Arc::new(|s: String| {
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
        r#"export async function f(){ return await __host.sleep('"ok"') }"#.into(),
    )
    .await
    .unwrap();
    let out = rt.call("m", "f", "[]".into()).await.unwrap();
    assert_eq!(out, r#""\"ok\"""#);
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
    let sleep: HostFn = Arc::new(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            Ok(s)
        }
        .boxed()
    });
    let host = HashMap::from([("sleep".to_string(), sleep)]);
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
        tokio::time::sleep(Duration::from_millis(20)).await;
        within(rt.call("m", "spin", "[]".into())).await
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
    let boom: HostFn = Arc::new(|_s: String| panic!("deliberate test panic"));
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
    let sleep: HostFn = Arc::new(|s: String| {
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
    assert_eq!(rt.call("m", "start", "[]".into()).await.unwrap(), "1");
    tokio::time::sleep(Duration::from_millis(600)).await;
    let err = within(rt.call("m", "ok", "[]".into())).await.unwrap_err();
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

#[tokio::test]
async fn flush_shares_the_command_slice() {
    // A sync call spends most of its slice, then queues a busy microtask. The post-command
    // flush continues the same turn of JS, so the microtask must trip at about one slice
    // from the call's start, not get a fresh slice of its own. The flush's limit error
    // replaces the call's `Ok` result, and the runtime is poisoned afterwards.
    let rt = RuntimeHandle::spawn(limits(256 * MIB, 300), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        r#"export function f(){
             const end = Date.now() + 250;
             while (Date.now() < end) {}
             queueMicrotask(() => { while(true){} });
             return 1;
           }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let start = Instant::now();
    let err = within(rt.call("m", "f", "[]".into())).await.unwrap_err();
    let took = start.elapsed();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    // With a fresh slice for the flush this would take at least 250 + 300 ms.
    assert!(took < Duration::from_millis(500), "tripped after {took:?}");
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}
