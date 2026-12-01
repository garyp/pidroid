//! Agent lifecycle: the runtime factory, the data-directory lock and layout, `close` and the
//! test hooks (Task 2).

mod common;

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentError, SubmitOutcome, WakeState};
use pidroid_core::datadir::{DataDir, DataDirError};
use pidroid_core::runtime::{
    AgentRuntime, HostTable, ModuleSource, QuickJsFactory, RuntimeError, RuntimeFactory,
    RuntimeHandle, RuntimeLimits,
};
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");

fn hello_script() -> Vec<Step> {
    script(FIXTURE)
}

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

async fn hello_server() -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![hello_script()])]).await
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

/// No request reaches it; for agents that never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

#[test]
fn runtime_handle_is_agent_runtime() {
    fn _f(_: &dyn AgentRuntime) {}
    fn _g(h: &RuntimeHandle) {
        _f(h)
    }
}

struct CountingFactory {
    inner: QuickJsFactory,
    spawns: Arc<AtomicUsize>,
}

impl RuntimeFactory for CountingFactory {
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        self.spawns.fetch_add(1, Ordering::SeqCst);
        self.inner.spawn(limits, host, modules)
    }
}

#[tokio::test]
async fn agent_uses_factory() {
    let dir = tempfile::tempdir().unwrap();
    let spawns = Arc::new(AtomicUsize::new(0));
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.runtime_factory = Arc::new(CountingFactory {
        inner: QuickJsFactory,
        spawns: spawns.clone(),
    });
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    assert_eq!(spawns.load(Ordering::SeqCst), 1);
    within("poison", agent.debug_poison_runtime())
        .await
        .unwrap();
    assert_eq!(spawns.load(Ordering::SeqCst), 2);
    within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(spawns.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn second_start_same_dir_locked() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    let res = within(
        "second start",
        Agent::start(test_config(dir.path(), NO_SERVER)),
    )
    .await;
    assert!(
        matches!(res, Err(AgentError::DataDirLocked)),
        "{:?}",
        res.err()
    );
    // The refused start left the running agent alone.
    within("transcript", agent.transcript()).await.unwrap();
}

#[tokio::test]
async fn close_then_reopen() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), &server.origin())),
    )
    .await
    .unwrap();
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let before = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(before.len(), 2, "{before:?}");
    within("close", agent.close()).await.unwrap();

    let agent = within(
        "reopen",
        Agent::start(test_config(dir.path(), &server.origin())),
    )
    .await
    .unwrap();
    let after = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(after, before);
    within("close 2", agent.close()).await.unwrap();
    assert_eq!(server.requests().len(), 1, "one model request");
}

#[tokio::test]
async fn layout_created() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    let root = dir.path();
    assert!(root.join("LOCK").is_file());
    assert!(root.join("db/harness.db").is_file());
    for d in [
        "db",
        "policy",
        "vfs/files",
        "vfs/inbox",
        "vfs/workspace",
        "vfs/extensions",
    ] {
        assert!(root.join(d).is_dir(), "{d} missing");
    }
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn debug_hooks_work() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    assert_eq!(agent.debug_eval("return 1 + 1").await.unwrap(), "2");
    let err = agent
        .debug_host_call("sql_open", r#"{"name":"../x.db"}"#.into())
        .await
        .unwrap_err();
    assert!(err.starts_with("BadHandle:"), "{err}");
}

#[tokio::test]
async fn debug_load_module_and_call() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    agent
        .debug_load_module("probe", "export async function add(a, b) { return a + b; }")
        .await
        .unwrap();
    assert_eq!(
        agent.debug_call("probe", "add", "[2, 3]").await.unwrap(),
        "5"
    );
    // The agent's own module is callable too.
    assert_eq!(
        agent.debug_call("agent", "transcript", "[]").await.unwrap(),
        "[]"
    );
    let res = agent.debug_call("probe", "missing", "[]").await;
    assert!(
        matches!(res, Err(AgentError::Runtime(RuntimeError::Js(_)))),
        "{res:?}"
    );
}

/// Opens the data directory, retrying while an old runtime's thread finishes exiting.
async fn open_when_released(dir: &std::path::Path) -> DataDir {
    within("lock release", async {
        loop {
            match DataDir::open(dir.to_path_buf()) {
                Ok(d) => return d,
                Err(DataDirError::Locked) => tokio::time::sleep(Duration::from_millis(20)).await,
                Err(e) => panic!("{e}"),
            }
        }
    })
    .await
}

#[tokio::test]
async fn lock_held_until_storage_closed() {
    // close(): storage still owned by a cloned host function.
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    let held = agent.debug_host_fn("sql_open").await.expect("sql_open");
    let res = within("close", agent.close()).await;
    assert!(
        matches!(&res, Err(AgentError::RestartFailed(m)) if m.contains("storage is still in use")),
        "{res:?}"
    );
    assert!(matches!(
        DataDir::open(dir.path().to_path_buf()),
        Err(DataDirError::Locked)
    ));
    drop(held);
    DataDir::open(dir.path().to_path_buf()).expect("released with the last storage owner");

    // drop(Agent): the same, and the old runtime's thread may hold it a moment longer.
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    let held = agent.debug_host_fn("sql_exec").await.expect("sql_exec");
    drop(agent);
    assert!(matches!(
        DataDir::open(dir.path().to_path_buf()),
        Err(DataDirError::Locked)
    ));
    drop(held);
    open_when_released(dir.path()).await;
}

/// Spawns once, then fails: a poisoned runtime cannot be replaced.
struct OneRuntimeFactory {
    spawns: AtomicUsize,
}

impl RuntimeFactory for OneRuntimeFactory {
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        if self.spawns.fetch_add(1, Ordering::SeqCst) > 0 {
            return Err(RuntimeError::Js("no more runtimes".into()));
        }
        QuickJsFactory.spawn(limits, host, modules)
    }
}

#[tokio::test]
async fn close_after_failed_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.runtime_factory = Arc::new(OneRuntimeFactory {
        spawns: AtomicUsize::new(0),
    });
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    let res = within("poison", agent.debug_poison_runtime()).await;
    assert!(matches!(res, Err(AgentError::RestartFailed(_))), "{res:?}");
    within("close", agent.close()).await.unwrap();
    let agent = within("reopen", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    within("transcript", agent.transcript()).await.unwrap();
    within("close 2", agent.close()).await.unwrap();
}

#[tokio::test]
async fn close_poisoned_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(test_config(dir.path(), NO_SERVER)))
        .await
        .unwrap();
    // A trip of the CPU slice restarts the runtime; the fresh one closes normally.
    within("poison", agent.debug_poison_runtime())
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();
    DataDir::open(dir.path().to_path_buf()).expect("released by close");
}

/// Every value of `agent.wake_state()` from now on, collected by a spawned task.
fn collect_wakes(agent: &Agent) -> Arc<std::sync::Mutex<Vec<WakeState>>> {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut rx = agent.wake_state();
    let out = seen.clone();
    tokio::spawn(async move {
        out.lock().unwrap().push(*rx.borrow_and_update());
        while rx.changed().await.is_ok() {
            out.lock().unwrap().push(*rx.borrow_and_update());
        }
    });
    seen
}

/// Waits until `pred` holds for the collected values.
async fn wakes_until(
    seen: &std::sync::Mutex<Vec<WakeState>>,
    pred: impl Fn(&[WakeState]) -> bool,
) -> Vec<WakeState> {
    within("wake reports", async {
        loop {
            let v = seen.lock().unwrap().clone();
            if pred(&v) {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

const IDLE: WakeState = WakeState {
    active: false,
    at_ms: None,
};

#[tokio::test]
async fn wake_reported_during_turn() {
    let mut script = vec![Step::Sleep(Duration::from_millis(500))];
    script.extend(hello_script());
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script])]).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), &server.origin())),
    )
    .await
    .unwrap();
    assert_eq!(*agent.wake_state().borrow(), IDLE);
    let seen = collect_wakes(&agent);
    let outcome = within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let wakes = wakes_until(&seen, |v| {
        v.iter().any(|w| w.active) && v.last() == Some(&IDLE)
    })
    .await;
    assert_eq!(wakes.last(), Some(&IDLE), "{wakes:?}");
    within("close", agent.close()).await.unwrap();
}

/// The `debug_set_wake` hook (the awake-cap tests' active work) publishes like a runtime report,
/// and the next resume replaces it with the runtime's own answer.
#[tokio::test]
async fn debug_set_wake_publishes_until_resume() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let active = WakeState {
        active: true,
        at_ms: None,
    };
    agent.debug_set_wake(active);
    assert_eq!(*agent.wake_state().borrow(), active);
    let resumed = within("resume", agent.resume()).await.unwrap();
    assert!(!resumed.active, "{resumed:?}");
    assert_eq!(*agent.wake_state().borrow(), resumed);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn parked_turn_reports_inactive() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WRITE), hello_script()],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), &server.origin())),
    )
    .await
    .unwrap();
    let seen = collect_wakes(&agent);
    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let wakes = wakes_until(&seen, |v| {
        v.iter().any(|w| w.active) && v.last().is_some_and(|w| !w.active)
    })
    .await;
    let latest = *agent.wake_state().borrow();
    assert!(!latest.active, "{latest:?} after {wakes:?}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn close_timeout_releases_dir() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.close_timeout = Duration::from_secs(1);
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    agent
        .debug_call("agent", "debugHangClose", "[]")
        .await
        .unwrap();
    let res = tokio::time::timeout(Duration::from_secs(6), agent.close())
        .await
        .expect("close returns within 6 s");
    assert!(matches!(res, Err(AgentError::CloseTimeout(_))), "{res:?}");
    DataDir::open(dir.path().to_path_buf()).expect("released by close");
}

/// `strip_source` (Q13): booted from bytecode, the bundle's functions have no source text, so
/// `Function.prototype.toString` gives QuickJS's `[native code]` stub; booted from source (the
/// control) it gives the real text. The probe reaches the loaded `agent` module by name.
#[tokio::test]
async fn bytecode_has_no_function_source() {
    let probe = r#"
        import * as agent from "agent";
        export function src(name) { return String(agent[name]); }
    "#;
    for from_source in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path(), NO_SERVER);
        cfg.debug_boot_from_source = from_source;
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        within("probe", agent.debug_load_module("probe", probe))
            .await
            .unwrap();
        for export in ["boot", "transcript"] {
            let text = within(
                "src",
                agent.debug_call("probe", "src", &format!("[\"{export}\"]")),
            )
            .await
            .unwrap();
            let text: String = serde_json::from_str(&text).unwrap();
            if from_source {
                assert!(!text.contains("[native code]"), "{export}: {text}");
                assert!(text.contains(';'), "{export} source: {text}");
            } else {
                assert!(text.contains("[native code]"), "{export}: {text}");
                assert!(!text.contains(';'), "{export} leaked source: {text}");
            }
        }
        within("close", agent.close()).await.unwrap();
    }
}

/// QuickJS does not verify bytecode, so the runtime reads none but the embedded bundle's.
#[tokio::test]
async fn foreign_bytecode_refused() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()).unwrap();
    let res = within(
        "load",
        AgentRuntime::load_bytecode(
            &rt,
            "x",
            b"not bytecode",
            pidroid_core::runtime::Trust::Bundled,
        ),
    )
    .await;
    assert!(
        matches!(&res, Err(RuntimeError::Js(m)) if m.contains("only the embedded")),
        "{res:?}"
    );
    rt.shutdown().await;
}

/// The embedded bytecode is the module named "agent": it is never loaded under another name.
#[tokio::test]
async fn agent_bytecode_only_as_agent() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()).unwrap();
    let res = within(
        "load",
        AgentRuntime::load_bytecode(
            &rt,
            "other",
            pidroid_core::agent::BUNDLE_BYTECODE,
            pidroid_core::runtime::Trust::Bundled,
        ),
    )
    .await;
    assert!(
        matches!(&res, Err(RuntimeError::Js(m)) if m.contains("only as module \"agent\"")),
        "{res:?}"
    );
    rt.shutdown().await;
}

/// A measurement, not a test: the median of 5 `Agent::start` times booting from bytecode and
/// from source. Run with `--ignored --nocapture`.
#[tokio::test]
#[ignore = "measurement; run with --ignored --nocapture"]
async fn boot_times_source_vs_bytecode() {
    for from_source in [false, true] {
        let mut times = Vec::new();
        for _ in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let mut cfg = test_config(dir.path(), NO_SERVER);
            cfg.debug_boot_from_source = from_source;
            let t0 = std::time::Instant::now();
            let agent = within("start", Agent::start(cfg)).await.unwrap();
            times.push(t0.elapsed());
            let phases: Vec<String> = pidroid_core::agent::debug_boot_phases()
                .iter()
                .map(|(n, ms)| format!("{n}={ms:.1}"))
                .collect();
            eprintln!("  phases (ms): {}", phases.join(" "));
            within("close", agent.close()).await.unwrap();
        }
        times.sort();
        let mode = if from_source { "source" } else { "bytecode" };
        eprintln!("boot from {mode}: median {:?} of {times:?}", times[2]);
    }
}

/// A runtime that puts global `name` back on `globalThis` right after the bundle loads, as a
/// bundle that failed to take it would leave it.
struct Replants {
    inner: Arc<dyn AgentRuntime>,
    name: &'static str,
}

#[async_trait::async_trait]
impl AgentRuntime for Replants {
    async fn load_module(
        &self,
        name: &str,
        source: String,
        trust: pidroid_core::runtime::Trust,
    ) -> Result<(), RuntimeError> {
        self.inner.load_module(name, source, trust).await?;
        if name == "agent" {
            self.replant().await?;
        }
        Ok(())
    }
    async fn load_bytecode(
        &self,
        name: &str,
        bytecode: &'static [u8],
        trust: pidroid_core::runtime::Trust,
    ) -> Result<(), RuntimeError> {
        self.inner.load_bytecode(name, bytecode, trust).await?;
        self.replant().await
    }
    async fn call(
        &self,
        module: &str,
        export: &str,
        args: pidroid_core::runtime::Message,
    ) -> Result<pidroid_core::runtime::Message, RuntimeError> {
        self.inner.call(module, export, args).await
    }
    async fn shutdown(&self) {
        self.inner.shutdown().await
    }
    fn limits(&self) -> RuntimeLimits {
        self.inner.limits()
    }
}

impl Replants {
    async fn replant(&self) -> Result<(), RuntimeError> {
        let src = format!("globalThis.{} = () => {{}};", self.name);
        self.inner
            .load_module("replant", src, pidroid_core::runtime::Trust::Untrusted)
            .await
    }
}

struct ReplantFactory(&'static str);

impl RuntimeFactory for ReplantFactory {
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        Ok(Arc::new(Replants {
            inner: QuickJsFactory.spawn(limits, host, modules)?,
            name: self.0,
        }))
    }
}

/// Start refuses a bundle that left the raw host table or the fetch shim's call-lookup setter
/// on `globalThis` (`approvals.ts` skips registering silently when the setter is missing, so
/// only this check catches a lookup that was never set).
#[tokio::test]
async fn start_refuses_globals_left_by_the_bundle() {
    for name in ["__host", "__pidroidSetCallLookup"] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path(), NO_SERVER);
        cfg.runtime_factory = Arc::new(ReplantFactory(name));
        let res = within("start", Agent::start(cfg)).await;
        let err = res
            .err()
            .unwrap_or_else(|| panic!("{name}: start succeeded"));
        assert!(err.to_string().contains("on globalThis"), "{name}: {err}");
    }
}
