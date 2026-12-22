//! Teardown of a runtime in a messy state must not abort the process.
//!
//! Ported from v1 (branch claude/local-llm-llama-cpp-2f5ksi, commits 770e04f and 3cacc6f): there,
//! an unsettled host-call promise or an OOM inside a promise job at teardown left objects on
//! QuickJS's `gc_obj_list`, so `JS_FreeRuntime`'s `assert(list_empty(&rt->gc_obj_list))` aborted
//! the process and lost a result that had already come back. rquickjs-sys builds QuickJS with
//! assertions on (no `disable-assertions` feature), so the same assertion would abort this test
//! binary (checked 2026-12-03: a leaked `Persistent` aborts a test binary there with SIGABRT). Each case tears the runtime down both ways the app does: dropping every handle (the
//! actor stops on its own) and `shutdown` followed by a fresh runtime (recycling).

use crate::common;

use common::gate::eventually;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use pidroid_core::runtime::{
    json_host_fn, AgentRuntime, HostFn, NoModules, RuntimeError, RuntimeHandle, RuntimeLimits,
};

const MIB: usize = 1024 * 1024;

async fn within<T>(fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .expect("did not finish within 10 s")
}

fn limits(heap_bytes: usize) -> RuntimeLimits {
    RuntimeLimits {
        heap_bytes,
        cpu_slice: Duration::from_millis(2000),
        trusted_load_slice: RuntimeLimits::default().trusted_load_slice,
    }
}

/// What `hang` counts: its calls and the drops of their futures.
#[derive(Default)]
struct Hangs {
    started: AtomicUsize,
    dropped: AtomicUsize,
}

impl Hangs {
    /// Waits until JS has made `n` calls to `hang` in all.
    async fn started(&self, n: usize) {
        eventually("the host calls to start", || async {
            (self.started.load(Ordering::SeqCst) >= n).then_some(())
        })
        .await;
    }
}

/// Counts the drop of the host future it is moved into.
struct DropCount(Arc<Hangs>);

impl Drop for DropCount {
    fn drop(&mut self) {
        self.0.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

/// Host functions: `hang` never settles (it counts its calls and its futures' drops in the
/// returned [`Hangs`]), `sleep` settles after 10 ms.
fn host() -> (HashMap<String, HostFn>, Arc<Hangs>) {
    let hangs = Arc::new(Hangs::default());
    let h = hangs.clone();
    let hang: HostFn = json_host_fn(move |_s: String| {
        h.started.fetch_add(1, Ordering::SeqCst);
        let guard = DropCount(h.clone());
        async move {
            let _guard = guard;
            futures::future::pending::<Result<String, String>>().await
        }
        .boxed()
    });
    let sleep: HostFn = json_host_fn(|s: String| {
        async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            Ok(s)
        }
        .boxed()
    });
    (
        HashMap::from([("hang".to_string(), hang), ("sleep".to_string(), sleep)]),
        hangs,
    )
}

fn spawn(thread: &str, heap_bytes: usize) -> (RuntimeHandle, Arc<Hangs>) {
    let (host, hangs) = host();
    let rt =
        RuntimeHandle::spawn_named(thread, limits(heap_bytes), host, Arc::new(NoModules)).unwrap();
    (rt, hangs)
}

/// Whether a thread of this process is named `name` (Linux names are at most 15 bytes).
fn thread_alive(name: &str) -> bool {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return false;
    };
    tasks.flatten().any(|t| {
        std::fs::read_to_string(t.path().join("comm")).is_ok_and(|comm| comm.trim_end() == name)
    })
}

/// Waits until the actor thread `name` has exited, i.e. `JS_FreeRuntime` has run (an abort
/// there would have ended the process instead).
async fn wait_thread_gone(name: &str) {
    within(async {
        while thread_alive(name) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// A fresh runtime after a teardown works (the recycle path).
async fn fresh_runtime_works(thread: &str) {
    let (rt, _) = spawn(thread, 64 * MIB);
    rt.load_module("m", "export function ok(){ return 'fresh' }".into())
        .await
        .unwrap();
    let out = rt.call("m", "ok", "[]".into()).await.unwrap();
    assert_eq!(out.json, r#""fresh""#);
    rt.shutdown().await;
}

const UNSETTLED: &str = r#"
    export function start(){
      // Fire and forget: the promise and its resolve/reject functions stay alive.
      __host.hang("null").then(() => { globalThis.never = true; });
      globalThis.parked = __host.hang("null");
      return { ok: "done", n: [1, 2, 3] };
    }
    export async function wait(){ await __host.hang("null"); return "resumed" }
"#;

const DONE: &str = r#"{"ok":"done","n":[1,2,3]}"#;

/// (a) A host call still unsettled when every handle is dropped.
#[tokio::test]
async fn unsettled_host_call_then_drop() {
    let thread = "td-unsettled-dr";
    let (rt, hangs) = spawn(thread, 64 * MIB);
    rt.load_module("m", UNSETTLED.into()).await.unwrap();
    let out = within(rt.call("m", "start", "[]".into())).await.unwrap();
    // A call parked on an unsettled host promise while the actor stops.
    let rt2 = rt.clone();
    let parked = tokio::spawn(async move { rt2.call("m", "wait", "[]".into()).await });
    hangs.started(3).await;
    assert!(thread_alive(thread), "the actor thread is found by name");
    drop(rt);
    // The parked call holds the last handle; aborting it drops that handle.
    parked.abort();
    let _ = parked.await;
    wait_thread_gone(thread).await;
    assert_eq!(
        out.json, DONE,
        "the returned result is intact after teardown"
    );
    assert_eq!(
        hangs.dropped.load(Ordering::SeqCst),
        3,
        "every unsettled host future was dropped"
    );
    fresh_runtime_works("td-unsettled-d2").await;
}

/// (a) A host call still unsettled at `shutdown`, then a new runtime (recycling).
#[tokio::test]
async fn unsettled_host_call_then_recycle() {
    let (rt, hangs) = spawn("td-unsettled-rc", 64 * MIB);
    rt.load_module("m", UNSETTLED.into()).await.unwrap();
    let out = within(rt.call("m", "start", "[]".into())).await.unwrap();
    let rt2 = rt.clone();
    let parked = tokio::spawn(async move { rt2.call("m", "wait", "[]".into()).await });
    hangs.started(3).await;
    // Joins the actor thread, so `JS_FreeRuntime` has run once this returns.
    within(rt.shutdown()).await;
    assert_eq!(
        within(parked).await.unwrap().unwrap_err(),
        RuntimeError::Poisoned
    );
    assert_eq!(
        out.json, DONE,
        "the returned result is intact after teardown"
    );
    assert_eq!(hangs.dropped.load(Ordering::SeqCst), 3);
    fresh_runtime_works("td-unsettled-r2").await;
}

/// A job, run after `start` returned, fills the heap until QuickJS refuses an allocation. The
/// objects it made stay reachable from `globalThis` (and an unsettled host call stays parked),
/// so the heap is still full at teardown.
const OOM_IN_JOB: &str = r#"
    export function start(caught){
      globalThis.keep = [];
      globalThis.parked = __host.hang("null");
      __host.sleep("null").then(() => {
        if (caught) {
          try { for (let i = 0; ; i++) keep.push(String(i).padEnd(1024 * 1024, "x")); }
          catch (e) { globalThis.err = e; }
        } else {
          for (let i = 0; ; i++) keep.push(String(i).padEnd(1024 * 1024, "x"));
        }
      });
      return { ok: "done", n: [1, 2, 3] };
    }
    export function ok(){ return 1 }
"#;

/// Starts the OOM job and waits until the actor reports the heap at its cap.
async fn oom_in_job(rt: &RuntimeHandle, caught: bool) -> pidroid_core::runtime::Message {
    rt.load_module("m", OOM_IN_JOB.into()).await.unwrap();
    let out = within(rt.call("m", "start", format!("[{caught}]").as_str().into()))
        .await
        .unwrap();
    assert_eq!(out.json, DONE);
    // The job runs on the drive future after the host sleep; the next command finds the heap
    // at its cap (or the uncaught OOM already reported) and poisons the actor.
    let err = within(async {
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            match rt.call("m", "ok", "[]".into()).await {
                Ok(_) => continue,
                Err(e) => break e,
            }
        }
    })
    .await;
    assert!(
        matches!(err, RuntimeError::HeapExhausted | RuntimeError::Poisoned),
        "{err:?}"
    );
    assert_eq!(rt.limit_culprit(), Some(None), "the heap cap was hit");
    out
}

/// (b) An uncaught OOM inside a job, then every handle dropped.
#[tokio::test]
async fn oom_in_job_then_drop() {
    for (caught, thread) in [(false, "td-oom-drop"), (true, "td-oomc-drop")] {
        let (rt, hangs) = spawn(thread, 32 * MIB);
        let out = oom_in_job(&rt, caught).await;
        assert!(thread_alive(thread), "the actor thread is found by name");
        drop(rt);
        wait_thread_gone(thread).await;
        assert_eq!(
            out.json, DONE,
            "the returned result is intact after teardown"
        );
        assert_eq!(hangs.dropped.load(Ordering::SeqCst), 1);
    }
    fresh_runtime_works("td-oom-drop2").await;
}

/// (b) An OOM inside a job (uncaught and caught), then `shutdown` and a new runtime.
#[tokio::test]
async fn oom_in_job_then_recycle() {
    for caught in [false, true] {
        let (rt, hangs) = spawn("td-oom-recycle", 32 * MIB);
        let out = oom_in_job(&rt, caught).await;
        within(rt.shutdown()).await;
        assert_eq!(
            out.json, DONE,
            "the returned result is intact after teardown"
        );
        assert_eq!(hangs.dropped.load(Ordering::SeqCst), 1);
        fresh_runtime_works("td-oom-recycl2").await;
    }
}

/// This test process's live children whose name starts with `comm` (cut to 15 bytes).
fn children_named(comm: &str) -> BTreeSet<u32> {
    let me = std::process::id();
    let mut out = BTreeSet::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        // `pid (comm) state ppid …`.
        let Some((head, rest)) = stat.rsplit_once(") ") else {
            continue;
        };
        let name = head.split_once(" (").map_or("", |(_, c)| c);
        let ppid = rest.split(' ').nth(1).and_then(|p| p.parse::<u32>().ok());
        if name.starts_with(comm) && ppid == Some(me) {
            out.insert(pid);
        }
    }
    out
}

fn pid_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// Rust kills a runtime's children when it discards the runtime (2c parked minor, L67): with the
/// runtime in a child (Part B) and a codemode script computing in a child of its own, a discard
/// (the runtime hit its CPU limit) kills both, and no pid of theirs survives; the agent goes on
/// in a fresh runtime child.
#[tokio::test(flavor = "multi_thread")]
async fn discard_kills_children() {
    use pidroid_core::agent::Agent;
    use pidroid_core::runtime_child::{DesktopSpawner, RemoteFactory};
    use test_support::ScriptedServer;

    const SPIN: &str = include_str!("fixtures/codemode_spin.sse");
    const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![common::script(SPIN), common::script(HELLO)],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let factory = Arc::new(RemoteFactory::new(Arc::new(
        DesktopSpawner::beside_current_exe(),
    )));
    let mut cfg = common::test_config(dir.path(), &server.origin());
    cfg.runtime_factory = factory.clone();
    let agent = Arc::new(common::within("start", Agent::start(cfg)).await.unwrap());
    let runtime = factory.last_pid().expect("the runtime child's pid");
    assert_eq!(children_named("pidroid-runtime"), BTreeSet::from([runtime]));

    let a = agent.clone();
    let turn = tokio::spawn(async move { a.submit("spin", "r1", None).await });
    let script = common::within("the script's child", async {
        loop {
            if let Some(pid) = children_named("pidroid-codemod").into_iter().next() {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pid_alive(script), "the script's child is computing");

    // The discard: the runtime's CPU limit trips, and the agent replaces it.
    common::within("poison", agent.debug_poison_runtime())
        .await
        .unwrap();
    // Killed by the discard, not by the script's own 10 s compute limit.
    for pid in [runtime, script] {
        tokio::time::timeout(Duration::from_secs(2), async {
            while pid_alive(pid) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("child {pid} outlived the discard by 2 s"));
    }
    let fresh = factory.last_pid().unwrap();
    assert_ne!(fresh, runtime);
    assert_eq!(
        children_named("pidroid-runtime"),
        BTreeSet::from([fresh]),
        "only the fresh runtime child is left"
    );
    let _ = common::within("the turn", turn).await;
    let agent = Arc::into_inner(agent).expect("the turn let go of the agent");
    common::within("close", agent.close()).await.unwrap();
    common::within("the last child's death", async {
        while pid_alive(fresh) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(children_named("pidroid-runtime").is_empty());
    assert!(children_named("pidroid-codemod").is_empty());
}
