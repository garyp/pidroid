use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Arc;
#[cfg(feature = "test-hooks")]
use std::sync::Mutex;
use std::time::Duration;
#[cfg(feature = "test-hooks")]
use std::time::Instant;

use futures::FutureExt;
#[cfg(feature = "test-hooks")]
use pidroid_core::runtime::{AgentRuntime, Trust};
use pidroid_core::runtime::{
    CpuAccount, HostFn, RuntimeError, RuntimeHandle, RuntimeLimits, ThreadCpuClock,
};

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
        ..RuntimeLimits::default()
    }
}

/// A host function `record(json)` that pushes its (numeric) argument to the returned list
/// synchronously, when JS calls it. Readings taken by a loop that later trips the watchdog
/// survive the poisoned runtime here (ruling P3).
#[cfg(feature = "test-hooks")]
fn recorder() -> (HostFn, Arc<Mutex<Vec<f64>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let f: HostFn = Arc::new(move |json: String| {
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
    // The trip happened in no command; the first command to observe it reports it.
    let err = within(rt.call("m", "ok", "[]".into())).await.unwrap_err();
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

/// Limits for the cumulative-budget tests: a 500 ms bucket draining 50 ms per wall second,
/// with the default (2 s) slice, far above anything one callback burns.
fn bucket_limits() -> RuntimeLimits {
    RuntimeLimits {
        cpu_window: Duration::from_secs(10),
        cpu_window_budget: Duration::from_millis(500),
        ..RuntimeLimits::default()
    }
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

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn async_runaway_stopped() {
    // Each callback burns 20 ms, far below the slice, then re-arms itself: only the
    // cumulative budget can stop it. At ~100% CPU against a 50 ms/s drain, the 500 ms
    // bucket overflows after about 0.55 s.
    let rt = RuntimeHandle::spawn(bucket_limits(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        format!(
            r#"export function start(){{
                 const tick = () => {{ {} setTimeout(tick, 0); }};
                 setTimeout(tick, 0);
                 return 1;
               }}
               export function ok(){{ return 1 }}"#,
            burn_js(20)
        ),
    )
    .await
    .unwrap();
    assert_eq!(rt.call("m", "start", "[]".into()).await.unwrap(), "1");
    let t0 = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        match rt.call("m", "ok", "[]".into()).await {
            Ok(_) => assert!(
                t0.elapsed() < Duration::from_secs(3),
                "async runaway still running after {:?}",
                t0.elapsed()
            ),
            Err(e) => {
                // The trip happened in a timer callback: the first command to observe it
                // reports it.
                assert_eq!(e, RuntimeError::CpuBudgetExceeded);
                break;
            }
        }
    }
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(2500), "stopped after {took:?}");
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn bounded_bursts_survive() {
    // 40 x 20 ms = 800 ms in total, above the 500 ms capacity: only draining (20 ms per
    // 400 ms gap) keeps the bucket below it.
    let sleep: HostFn = Arc::new(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            Ok(s)
        }
        .boxed()
    });
    let host = HashMap::from([("sleep".to_string(), sleep)]);
    let rt = RuntimeHandle::spawn(bucket_limits(), host).unwrap();
    rt.load_module(
        "m",
        format!(
            r#"export async function bursts(){{
                 for (let i = 0; i < 40; i++) {{ {} await __host.sleep("null"); }}
                 return "done";
               }}
               export function ok(){{ return 1 }}"#,
            burn_js(20)
        ),
    )
    .await
    .unwrap();
    let out = tokio::time::timeout(Duration::from_secs(60), rt.call("m", "bursts", "[]".into()))
        .await
        .expect("bursts did not finish");
    assert_eq!(out, Ok(r#""done""#.to_string()));
    assert_eq!(rt.call("m", "ok", "[]".into()).await, Ok("1".to_string()));
}

/// Burns `ms` of the calling thread's CPU.
fn burn_thread_cpu(ms: u64) {
    let t = ThreadCpuClock::now();
    while ThreadCpuClock::now() - t < Duration::from_millis(ms) {
        std::hint::spin_loop();
    }
}

/// A host function that runs `work` on the blocking pool inside `cpu.charged(..)`, as the
/// SQLite (and later VFS) host functions do.
fn blocking_host(cpu: &CpuAccount, work: fn()) -> HostFn {
    let cpu = cpu.clone();
    Arc::new(move |_s: String| {
        let cpu = cpu.clone();
        async move {
            tokio::task::spawn_blocking(move || cpu.charged(work))
                .await
                .map_err(|e| e.to_string())?;
            Ok("null".to_string())
        }
        .boxed()
    })
}

/// Spawns a runtime whose `work` host function is [`blocking_host`] over `work`, sharing the
/// runtime's account, and calls it 5 times from JS. Returns whether the runtime is poisoned.
async fn five_blocking_calls(work: fn()) -> bool {
    let lim = bucket_limits();
    let cpu = CpuAccount::new(&lim);
    let host = HashMap::from([("work".to_string(), blocking_host(&cpu, work))]);
    let rt = RuntimeHandle::spawn_with_cpu(lim, host, cpu).unwrap();
    rt.load_module(
        "m",
        r#"export async function run(){
             for (let i = 0; i < 5; i++) await __host.work("null");
             return 1;
           }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let run = tokio::time::timeout(Duration::from_secs(20), rt.call("m", "run", "[]".into()))
        .await
        .expect("blocking calls did not finish");
    match rt.call("m", "ok", "[]".into()).await {
        Ok(_) => {
            assert_eq!(run, Ok("1".to_string()));
            false
        }
        Err(e) => {
            // The trip is seen when a blocking call's promise resolves (or at the next host
            // call): the awaiting command gets it, and the runtime is poisoned after.
            assert_eq!(run, Err(RuntimeError::CpuBudgetExceeded));
            assert_eq!(e, RuntimeError::Poisoned);
            true
        }
    }
}

#[tokio::test]
async fn blocking_host_cpu_charged() {
    // Ruling R-c: 5 x 200 ms of blocking-closure CPU in ~1 s overflows the 500 ms bucket.
    assert!(five_blocking_calls(|| burn_thread_cpu(200)).await);
    // Sleeping on the blocking pool costs no CPU.
    assert!(!five_blocking_calls(|| std::thread::sleep(Duration::from_millis(200))).await);
}

/// A runtime whose `burn` host function burns 600 ms on the blocking pool (more than the
/// whole 500 ms bucket) and whose `count` host function counts its calls.
fn burn_and_count() -> (RuntimeHandle, Arc<AtomicUsize>) {
    let lim = bucket_limits();
    let cpu = CpuAccount::new(&lim);
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let count: HostFn = Arc::new(move |_s: String| {
        c.fetch_add(1, AtomicOrdering::SeqCst);
        async { Ok("null".to_string()) }.boxed()
    });
    let host = HashMap::from([
        (
            "burn".to_string(),
            blocking_host(&cpu, || burn_thread_cpu(600)),
        ),
        ("count".to_string(), count),
    ]);
    (
        RuntimeHandle::spawn_with_cpu(lim, host, cpu).unwrap(),
        calls,
    )
}

#[tokio::test]
async fn no_host_call_after_trip() {
    // A blocking call overflows the bucket by itself. Past that point the awaiting JS must not
    // resume (its `catch` and `finally` are skipped), and no host function may run.
    let (rt, calls) = burn_and_count();
    rt.load_module(
        "m",
        r#"export async function guarded(){
             try { await __host.burn("null") } catch (e) { __host.count("null") }
             finally { __host.count("null") }
             __host.count("null");
             return 1;
           }
           export function ok(){ return 1 }"#
            .into(),
    )
    .await
    .unwrap();
    let run = tokio::time::timeout(
        Duration::from_secs(20),
        rt.call("m", "guarded", "[]".into()),
    )
    .await
    .expect("guarded did not finish");
    assert_eq!(run, Err(RuntimeError::CpuBudgetExceeded));
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
    assert_eq!(
        rt.call("m", "ok", "[]".into()).await,
        Err(RuntimeError::Poisoned)
    );

    // The same with the rejection handled by `.then` handlers, which run as promise jobs in no
    // command: they may run, but every host call they make is refused.
    let (rt, calls) = burn_and_count();
    rt.load_module(
        "m",
        r#"export function handled(){
             __host.burn("null").then(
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
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    let err = rt.call("m", "ok", "[]".into()).await.unwrap_err();
    assert_eq!(err, RuntimeError::Poisoned);
}

#[tokio::test]
async fn busy_continuation_reports_limit() {
    // The trip happens in the promise job that resumes the call after `await`: QuickJS ends
    // the async function without settling its promise, so the call must still end, with the
    // limit error.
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
