//! `SandboxRuntime`: one capability-free QuickJS engine per job, on a thread of its own
//! (plan 2b Task 3). Phase 4 Task 5 runs each case that takes no host function on
//! `ProcessSandbox` too (`*_in_child`), which runs the job in a `pidroid-runtime` child.

use crate::common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::test_config;
use futures::FutureExt;
use pidroid_core::agent::Agent;
use pidroid_core::runtime::{
    HostFn, HostTable, Message, ModuleCode, ModuleSource, QuickJsSandbox, SandboxError, SandboxJob,
    SandboxLimits, SandboxRuntime, SANDBOX_HEAP_BYTES, SANDBOX_WALL,
};
use pidroid_core::runtime_child::{DesktopSpawner, ProcessSandbox};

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

/// The sandbox in a child process (needs `pidroid-runtime` built, F10).
fn process_sandbox() -> ProcessSandbox {
    ProcessSandbox::new(Arc::new(DesktopSpawner::beside_current_exe()))
}

/// A job calling `main` of module `m` (source `src`) with `args`, without the bundle.
fn job(src: &str, args: &str) -> SandboxJob {
    SandboxJob {
        host: HostTable::new(),
        modules: MapModules::new(&[], &[("m", src)]),
        bundle: None,
        module: "m".into(),
        export: "main".into(),
        args: Message::json(args),
        limits: SandboxLimits::default(),
    }
}

#[test]
fn default_limits() {
    let l = SandboxLimits::default();
    assert_eq!(l.runtime.heap_bytes, SANDBOX_HEAP_BYTES);
    assert_eq!(SANDBOX_HEAP_BYTES, 128 << 20);
    assert_eq!(l.runtime.cpu_slice, Duration::from_secs(2));
    assert_eq!(l.runtime.trusted_load_slice, Duration::from_secs(20));
    assert_eq!(l.wall, SANDBOX_WALL);
    assert_eq!(SANDBOX_WALL, Duration::from_secs(30));
}

async fn runs_one_module_and_returns_on(sb: &dyn SandboxRuntime) {
    let out = sb
        .run(job("export const main = (a) => a + 1;", "[41]"))
        .await
        .unwrap();
    assert_eq!(out, Message::json("42"));
}

#[tokio::test]
async fn runs_one_module_and_returns() {
    runs_one_module_and_returns_on(&QuickJsSandbox).await;
}

/// Phase 4 Task 5: the same job in a `pidroid-runtime` child process.
#[tokio::test]
async fn runs_one_module_and_returns_in_child() {
    runs_one_module_and_returns_on(&process_sandbox()).await;
}

async fn bundle_is_the_real_durable_on(sb: &dyn SandboxRuntime) {
    let src = r#"import { virtualModules } from "agent";
export const main = () => typeof virtualModules["@earendil-works/pi-durable"].MemoryStorage;"#;
    let mut j = job(src, "[]");
    j.modules = MapModules::new(&[(("m", "agent"), "agent")], &[("m", src)]);
    j.bundle = pidroid_core::jsbuild::test_support::base_code().cloned();
    let out = sb.run(j).await.unwrap();
    assert_eq!(out, Message::json(r#""function""#));
}

#[tokio::test]
async fn bundle_is_the_real_durable() {
    bundle_is_the_real_durable_on(&QuickJsSandbox).await;
}

/// Phase 4 Task 5: the same job in a `pidroid-runtime` child process.
#[tokio::test]
async fn bundle_is_the_real_durable_in_child() {
    bundle_is_the_real_durable_on(&process_sandbox()).await;
}

async fn sandbox_has_no_host_functions_on(sb: &dyn SandboxRuntime) {
    let src = r#"export async function main() {
  let fetched;
  try { await fetch("https://example.com"); fetched = "resolved"; }
  catch (e) { fetched = String(e && e.message); }
  return { host: typeof globalThis.__host, fetched };
}"#;
    let mut j = job(src, "[]");
    j.bundle = pidroid_core::jsbuild::test_support::base_code().cloned();
    let out = sb.run(j).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["host"], "undefined");
    let fetched = v["fetched"].as_str().unwrap();
    assert!(fetched.contains("fetch is unavailable"), "{fetched}");
}

#[tokio::test]
async fn sandbox_has_no_host_functions() {
    sandbox_has_no_host_functions_on(&QuickJsSandbox).await;
}

/// Phase 4 Task 5: the same job in a `pidroid-runtime` child process.
#[tokio::test]
async fn sandbox_has_no_host_functions_in_child() {
    sandbox_has_no_host_functions_on(&process_sandbox()).await;
}

#[tokio::test]
async fn runs_on_its_own_thread_with_only_its_host() {
    let seen = Arc::new(Mutex::new(None::<String>));
    let rec = seen.clone();
    let probe: HostFn = Arc::new(move |_m: Message| {
        *rec.lock().unwrap() = std::thread::current().name().map(str::to_string);
        futures::future::ready(Ok(Message::json("null"))).boxed()
    });
    let src = r#"export async function main() {
  if (typeof globalThis.__host.probe === "function") await globalThis.__host.probe("null");
  return typeof globalThis.__host.probe;
}"#;
    let mut first = job(src, "[]");
    // Without the bundle: its `host.ts` deletes `globalThis.__host` on load.
    first.bundle = None;
    first.host = HashMap::from([("probe".to_string(), probe)]);
    let out = QuickJsSandbox.run(first).await.unwrap();
    assert_eq!(out, Message::json(r#""function""#));
    assert_eq!(seen.lock().unwrap().as_deref(), Some("pidroid-sandbox"));

    let out = QuickJsSandbox.run(job(src, "[]")).await.unwrap();
    assert_eq!(out, Message::json(r#""undefined""#));
}

async fn cpu_and_heap_limits_on(sb: &dyn SandboxRuntime) {
    let spin = sb
        .run(job("export function main() { for (;;) {} }", "[]"))
        .await;
    assert_eq!(spin, Err(SandboxError::Limit));

    let mut bomb = job(
        "export function main() { const a = []; for (;;) a.push(new Array(1e6)); }",
        "[]",
    );
    bomb.limits.runtime.heap_bytes = 32 << 20;
    assert_eq!(sb.run(bomb).await, Err(SandboxError::Limit));
}

#[tokio::test]
async fn cpu_and_heap_limits() {
    cpu_and_heap_limits_on(&QuickJsSandbox).await;
}

/// Phase 4 Task 5: the same job in a `pidroid-runtime` child process.
#[tokio::test]
async fn cpu_and_heap_limits_in_child() {
    cpu_and_heap_limits_on(&process_sandbox()).await;
}

/// A job that swallows running out of memory and returns normally still hit its limit (plan 2b
/// Task 5: a test runner catches every case's error): a promise executor's refusal rejects the
/// promise, and QuickJS throws a catchable `null` when it cannot allocate the error itself.
/// `runtime_limits::out_of_memory_a_script_can_still_catch` shows both are caught.
async fn caught_out_of_memory_is_a_limit_on(sb: &dyn SandboxRuntime) {
    for src in [
        r#"export async function main() {
  await new Promise(() => { new ArrayBuffer(1 << 30); }).catch(() => {});
  return "swallowed";
}"#,
        r#"export function main() {
  let a = null;
  try { for (;;) a = [a]; } catch (e) { a = null; return String(e); }
}"#,
    ] {
        let mut bomb = job(src, "[]");
        bomb.limits.runtime.heap_bytes = 32 << 20;
        assert_eq!(sb.run(bomb).await, Err(SandboxError::Limit), "{src}");
    }
}

#[tokio::test]
async fn caught_out_of_memory_is_a_limit() {
    caught_out_of_memory_is_a_limit_on(&QuickJsSandbox).await;
}

/// Phase 4 Task 5: the same job in a `pidroid-runtime` child process.
#[tokio::test]
async fn caught_out_of_memory_is_a_limit_in_child() {
    caught_out_of_memory_is_a_limit_on(&process_sandbox()).await;
}

/// Garbage near the cap that the collector can free is no limit, although the actor's check of
/// the heap is refused once before it collects.
#[tokio::test]
async fn collectable_garbage_near_the_cap_is_not_a_limit() {
    let mut kept = job(
        r#"export function main() {
  const all = [];
  for (let i = 0; i < 37; i++) { const o = { buf: new ArrayBuffer(1 << 20) }; o.self = o; all.push(o); }
  return "done";
}"#,
        "[]",
    );
    kept.limits.runtime.heap_bytes = 40 << 20;
    let out = QuickJsSandbox.run(kept).await;
    assert!(out.is_ok(), "{out:?}");
}

/// Sets its flag when dropped: the engine (and the host table holding it) is gone.
struct DropProbe(Arc<AtomicBool>);

impl Drop for DropProbe {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn wall_timeout() {
    let dropped = Arc::new(AtomicBool::new(false));
    let held = DropProbe(dropped.clone());
    let f: HostFn = Arc::new(move |_m: Message| {
        let _ = &held;
        futures::future::ready(Ok(Message::json("null"))).boxed()
    });
    let mut j = job("export const main = () => new Promise(() => {});", "[]");
    j.host = HashMap::from([("held".to_string(), f)]);
    j.limits.wall = Duration::from_secs(1);
    let start = Instant::now();
    let res = QuickJsSandbox.run(j).await;
    assert_eq!(res, Err(SandboxError::TimedOut(1)));
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the engine thread is still running"
    );
}

/// A job that resets its CPU slice with host calls, never tripping the watchdog, still ends at
/// the wall, and its engine is stopped.
#[tokio::test]
async fn wall_stops_a_job_that_keeps_resetting_its_slice() {
    let dropped = Arc::new(AtomicBool::new(false));
    let held = DropProbe(dropped.clone());
    let f: HostFn = Arc::new(move |_m: Message| {
        let _ = &held;
        futures::future::ready(Ok(Message::json("null"))).boxed()
    });
    let src = r#"export async function main() {
  for (;;) { await __host.f("null"); const t = Date.now(); while (Date.now() - t < 1800) {} }
}"#;
    let mut j = job(src, "[]");
    j.host = HashMap::from([("f".to_string(), f)]);
    j.limits.wall = Duration::from_secs(1);
    let start = Instant::now();
    let res = tokio::time::timeout(Duration::from_secs(10), QuickJsSandbox.run(j))
        .await
        .expect("the job ran past its wall");
    assert_eq!(res, Err(SandboxError::TimedOut(1)));
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the engine thread is still running"
    );
}

/// A module source that panics.
struct PanickingModules;

impl ModuleSource for PanickingModules {
    fn resolve(&self, _base: &str, name: &str) -> Result<String, String> {
        Ok(name.to_string())
    }

    fn load(&self, _name: &str) -> Result<ModuleCode, String> {
        panic!("source bug")
    }
}

async fn panicking_module_source_is_js_on(sb: &dyn SandboxRuntime) {
    let mut j = job("", "[]");
    j.modules = Arc::new(PanickingModules);
    assert_eq!(
        sb.run(j).await,
        Err(SandboxError::Js("module source failed".into()))
    );
}

#[tokio::test]
async fn panicking_module_source_is_js() {
    panicking_module_source_is_js_on(&QuickJsSandbox).await;
}

/// Phase 4 Task 5: the same job in a `pidroid-runtime` child process.
#[tokio::test]
async fn panicking_module_source_is_js_in_child() {
    panicking_module_source_is_js_on(&process_sandbox()).await;
}

async fn load_and_call_errors_are_js_on(sb: &dyn SandboxRuntime) {
    let res = sb
        .run(job(
            "export function main() { throw new Error('nope'); }",
            "[]",
        ))
        .await;
    match res {
        Err(SandboxError::Js(e)) => assert!(e.contains("nope"), "{e}"),
        other => panic!("{other:?}"),
    }
    let mut missing = job("", "[]");
    missing.module = "absent".into();
    match sb.run(missing).await {
        Err(SandboxError::Js(e)) => assert!(e.contains("absent"), "{e}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn load_and_call_errors_are_js() {
    load_and_call_errors_are_js_on(&QuickJsSandbox).await;
}

/// Phase 4 Task 5: the same job in a `pidroid-runtime` child process.
#[tokio::test]
async fn load_and_call_errors_are_js_in_child() {
    load_and_call_errors_are_js_on(&process_sandbox()).await;
}

#[tokio::test]
async fn agent_stays_responsive_while_sandbox_spins() {
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::start(test_config(dir.path(), "http://127.0.0.1:9"))
        .await
        .unwrap();
    assert_eq!(agent.debug_eval("return 1 + 1").await.unwrap(), "2");

    let mut spin = job("export function main() { for (;;) {} }", "[]");
    spin.limits.runtime.cpu_slice = Duration::from_secs(3);
    let started = Instant::now();
    let sandbox = tokio::spawn(QuickJsSandbox.run(spin));
    // Let the job start spinning.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let t = Instant::now();
    assert_eq!(agent.debug_eval("return 1 + 1").await.unwrap(), "2");
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "{:?}",
        t.elapsed()
    );
    assert!(!sandbox.is_finished(), "the job stopped before the probe");
    assert_eq!(sandbox.await.unwrap(), Err(SandboxError::Limit));
    assert!(started.elapsed() >= Duration::from_secs(3));
    agent.close().await.unwrap();
}
