//! Part B (Phase 4 Task 10): the agent's runtime in a `pidroid-runtime` child process
//! ([`RemoteFactory`] over the desktop spawner). The core answers the child's host calls and
//! imports, and treats every frame from it as hostile: a breach, silence past the core's own
//! wall, or the child's death kills it and reads as `Poisoned`, so the agent reopens the Harness.
//!
//! Needs the child binary built with test hooks (its hostile modes):
//! `cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks`.

use crate::{approvals, common};

use common::{script, test_config, tool_call_sse, tool_calls_sse, tool_results, within};

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use futures::FutureExt;
use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::broker::{ApprovalAnswer, ApprovalChannel, GrantScope};
use pidroid_core::runtime::{
    json_host_fn, AgentRuntime, HostTable, Message, ModuleCode, ModuleSource, NoModules,
    QuickJsFactory, RuntimeError, RuntimeFactory, RuntimeLimits, Trust,
};
use pidroid_core::runtime_child::{DesktopSpawner, RemoteFactory};
use serde_json::json;
use test_support::{ScriptedServer, Step};

const MIB: usize = 1024 * 1024;
const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const RENDER_UI: &str = include_str!("fixtures/anthropic_render_ui.sse");

fn spawner() -> DesktopSpawner {
    let s = DesktopSpawner::beside_current_exe();
    assert!(
        s.exe().is_file(),
        "{} is missing: build it with `cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks`",
        s.exe().display()
    );
    s
}

fn remote() -> Arc<RemoteFactory> {
    Arc::new(RemoteFactory::new(Arc::new(spawner())))
}

/// A factory whose children run `pidroid-runtime hostile-runtime <case>`.
fn hostile(case: &str) -> Arc<RemoteFactory> {
    Arc::new(RemoteFactory::new(Arc::new(
        spawner().debug_args(&["hostile-runtime", case]),
    )))
}

fn limits(heap_bytes: usize, cpu_slice_ms: u64) -> RuntimeLimits {
    RuntimeLimits {
        heap_bytes,
        cpu_slice: Duration::from_millis(cpu_slice_ms),
        trusted_load_slice: RuntimeLimits::default().trusted_load_slice,
    }
}

/// `h`: answers its argument.
fn echo_host() -> HostTable {
    HashMap::from([(
        "h".to_string(),
        json_host_fn(|s: String| async move { Ok(s) }.boxed()),
    )])
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Waits until process `pid` is gone (killed and reaped).
async fn gone(pid: u32) {
    within("the child's death", async {
        while alive(pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// Whether a thread of this process is named `name`.
fn thread_alive(name: &str) -> bool {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return false;
    };
    tasks.flatten().any(|t| {
        std::fs::read_to_string(t.path().join("comm")).is_ok_and(|comm| comm.trim_end() == name)
    })
}

/// A hostile child's breach: the call fails `Poisoned`, the child is killed and reaped, and
/// every later call fails `Poisoned` too.
async fn breach_kills(case: &str) {
    let factory = hostile(case);
    let rt = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().expect("the desktop child's pid");
    assert!(alive(pid));
    let t0 = Instant::now();
    let res = within(case, rt.call("m", "f", "[]".into())).await;
    assert_eq!(res, Err(RuntimeError::Poisoned), "{case}");
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "{case}: killed at the breach, not at the wall ({:?})",
        t0.elapsed()
    );
    gone(pid).await;
    assert_eq!(
        rt.call("m", "f", "[]".into()).await,
        Err(RuntimeError::Poisoned)
    );
    rt.shutdown().await;
}

/// Rust refuses a host call to a name the core never listed: the child is killed.
#[tokio::test(flavor = "multi_thread")]
async fn host_call_unknown_name_kills() {
    breach_kills("unknown-host").await;
}

/// Rust refuses a reply to a request it never made, and a child request id used twice: the child
/// is killed.
#[tokio::test(flavor = "multi_thread")]
async fn host_reply_id_mismatch_kills() {
    breach_kills("reply-id-mismatch").await;
    breach_kills("host-id-reuse").await;
}

/// Rust refuses a reply whose head lists more bytes than `boundary.rs` lets one message carry,
/// before reading them: the child is killed.
#[tokio::test(flavor = "multi_thread")]
async fn message_over_cap_kills() {
    breach_kills("oversize-reply").await;
}

/// Rust kills a child that stays silent while a request is in flight, at its own wall
/// (`cpu_slice` × 4, at least 10 s), without relying on the child's watchdog.
#[tokio::test(flavor = "multi_thread")]
async fn silent_child_hits_core_wall() {
    let factory = hostile("silent");
    let rt = factory
        .spawn(limits(64 * MIB, 100), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    let t0 = Instant::now();
    let res = within("silent call", rt.call("m", "f", "[]".into())).await;
    let took = t0.elapsed();
    assert_eq!(res, Err(RuntimeError::Poisoned));
    assert!(
        took >= Duration::from_secs(10) && took < Duration::from_secs(14),
        "killed after {took:?}"
    );
    gone(pid).await;
    rt.shutdown().await;
}

/// A call that waits in a JS timer longer than the wall is not killed: the child's engine thread
/// answers its pings, so the core hears from it.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_child_is_not_killed() {
    let factory = remote();
    let rt = factory
        .spawn(limits(64 * MIB, 100), echo_host(), Arc::new(NoModules))
        .unwrap();
    rt.load_module(
        "m",
        "export async function wait(ms){ await new Promise(r => setTimeout(r, ms)); const [reply] = await __host.h('\"done\"'); return JSON.parse(reply) }".into(),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    let out = within("wait", rt.call("m", "wait", "[12000]".into()))
        .await
        .unwrap();
    assert_eq!(out.json, r#""done""#);
    rt.shutdown().await;
}

/// The heap cap and the CPU slice are the child's: it reports each (and the core forwards the
/// limit), and no runtime thread runs in the core.
#[tokio::test(flavor = "multi_thread")]
async fn heap_cap_and_cpu_slice_reported_by_child() {
    let factory = remote();
    let rt = factory
        .spawn(limits(32 * MIB, 2000), HashMap::new(), Arc::new(NoModules))
        .unwrap();
    assert!(
        !thread_alive("pidroid-js"),
        "the runtime's engine thread is in the core"
    );
    rt.load_module(
        "m",
        r#"export function grow(){
             const keep = [];
             for (let i = 0; ; i++) keep.push(String(i).padEnd(1024 * 1024, "x"));
           }"#
        .into(),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    let err = within("grow", rt.call("m", "grow", "[]".into()))
        .await
        .unwrap_err();
    assert_eq!(err, RuntimeError::HeapExhausted);
    assert_eq!(rt.limit_culprit(), Some(None));
    assert_eq!(
        rt.call("m", "grow", "[]".into()).await,
        Err(RuntimeError::Poisoned)
    );
    rt.shutdown().await;

    let rt = factory
        .spawn(limits(256 * MIB, 200), HashMap::new(), Arc::new(NoModules))
        .unwrap();
    assert_eq!(rt.limit_culprit(), None);
    rt.load_module(
        "m",
        "export function spin(){ while (true) {} }".into(),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    let t0 = Instant::now();
    let err = within("spin", rt.call("m", "spin", "[]".into()))
        .await
        .unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    assert_eq!(rt.limit_culprit(), Some(None));
    assert_eq!(
        rt.call("m", "spin", "[]".into()).await,
        Err(RuntimeError::Poisoned)
    );
    rt.shutdown().await;
}

/// The child names the installed extension whose code hit the limit, and the core forwards it,
/// as the in-process runtime reports it.
#[tokio::test(flavor = "multi_thread")]
async fn limit_culprit_forwarded() {
    let factories: [Arc<dyn RuntimeFactory>; 2] = [Arc::new(QuickJsFactory), remote()];
    let mut seen = Vec::new();
    for factory in factories {
        let rt = factory
            .spawn(limits(256 * MIB, 200), HashMap::new(), Arc::new(NoModules))
            .unwrap();
        rt.load_module(
            "ext:spinner@1.2.0/index.js",
            "export function spin(){ while (true) {} }".into(),
            Trust::Untrusted,
        )
        .await
        .unwrap();
        let err = within(
            "spin",
            rt.call("ext:spinner@1.2.0/index.js", "spin", "[]".into()),
        )
        .await
        .unwrap_err();
        assert_eq!(err, RuntimeError::CpuBudgetExceeded);
        seen.push(rt.limit_culprit());
        let stats = rt.limit_stats().unwrap();
        assert!(stats.cpu && stats.heap_used.is_none(), "{stats:?}");
        rt.shutdown().await;
    }
    assert_eq!(seen[1], Some(Some("spinner@1.2.0".to_string())));
    assert_eq!(seen[0], seen[1]);
}

/// Serves `x` as bytecode that is not the bundle's: the core can only name it, and the child
/// admits a name only for its own embedded agent chunks.
struct ForeignBytecode;

impl ModuleSource for ForeignBytecode {
    fn resolve(&self, _base: &str, name: &str) -> Result<String, String> {
        Ok(name.to_string())
    }

    fn load(&self, _name: &str) -> Result<ModuleCode, String> {
        Ok(ModuleCode::Bytecode(b"\x02not bytecode"))
    }
}

/// A corrupt load answers an error, not a hang or a death, and the child still serves a good load
/// after it (the child is untrusted by the core, but the core's boot must see an error).
#[tokio::test(flavor = "multi_thread")]
async fn child_survives_a_corrupt_load() {
    let factory = remote();
    let rt = factory
        .spawn(limits(64 * MIB, 2000), HashMap::new(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().expect("the desktop child's pid");
    let good = pidroid_core::runtime::compile_modules("export function v() { return 7; }", &[])
        .unwrap()
        .remove(0)
        .1;
    let mut corrupt = vec![good[0]];
    corrupt.extend_from_slice(&good[1..good.len() / 2]);
    let mut wrong_version = good.clone();
    wrong_version[0] = wrong_version[0].wrapping_add(1);
    for (what, name, bytes) in [
        ("cut short", "agent", corrupt),
        ("wrong version", "agent", wrong_version),
        ("empty", "agent", Vec::new()),
        ("a chunk of nothing", "chunks/x.mjs", vec![0u8; 64]),
    ] {
        let res = within(what, rt.load_bytecode(name, bytes, Trust::Bundled)).await;
        assert!(matches!(res, Err(RuntimeError::Js(_))), "{what}: {res:?}");
        assert!(alive(pid), "{what}: the child died");
    }
    within("good load", rt.load_bytecode("agent", good, Trust::Bundled))
        .await
        .unwrap();
    assert_eq!(rt.call("agent", "v", "[]".into()).await.unwrap().json, "7");
    rt.shutdown().await;
}

/// The child refuses bytes that cannot be this build's bytecode, and an import the core answers
/// with bytecode under a name that is no agent chunk (nothing was loaded under it, and the child
/// embeds none), and the runtime goes on working.
#[tokio::test(flavor = "multi_thread")]
async fn foreign_bytecode_refused_in_child() {
    let factory = remote();
    let rt = factory
        .spawn(
            limits(64 * MIB, 2000),
            HashMap::new(),
            Arc::new(ForeignBytecode),
        )
        .unwrap();
    let err = rt
        .load_bytecode("foreign", b"\x02not bytecode".to_vec(), Trust::Bundled)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RuntimeError::Js(e) if e.contains("not this build's QuickJS bytecode")),
        "{err:?}"
    );
    let err = rt
        .load_module(
            "m",
            "import 'x'; export const y = 1".into(),
            Trust::Untrusted,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RuntimeError::Js(e) if e.contains("no bytecode was loaded under x")),
        "{err:?}"
    );
    rt.load_module("ok", "export const v = 7".into(), Trust::Untrusted)
        .await
        .unwrap();
    rt.load_module(
        "m2",
        "import { v } from 'ok'; export function get(){ return v }".into(),
        Trust::Untrusted,
    )
    .await
    .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(rt.call("m2", "get", "[]".into()).await.unwrap().json, "7");
    rt.shutdown().await;
}

/// The model calls a `/workspace` write, `render_ui` and `tool_search`, one per answer, then
/// answers: the turn in the child gives the transcript and tool results the in-process one does.
#[tokio::test(flavor = "multi_thread")]
async fn turn_against_mock_remote() {
    let mut runs = Vec::new();
    let factories: [Arc<dyn RuntimeFactory>; 2] = [Arc::new(QuickJsFactory), remote()];
    for factory in factories {
        let answers = [
            tool_calls_sse(&[(
                "write",
                json!({"path": "/workspace/remote.txt", "content": "written in a turn"}),
            )]),
            RENDER_UI.to_string(),
            tool_call_sse("tool_search", &json!({"query": "render"})),
            HELLO.to_string(),
        ];
        let scripts: Vec<Vec<Step>> = answers.iter().map(|a| script(a)).collect();
        let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path(), &server.origin());
        cfg.runtime_factory = factory;
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        within("submit", agent.submit("do the three things", "r1", None))
            .await
            .unwrap();
        assert!(agent.approvals().pending().unwrap().is_empty());
        let written = std::fs::read_to_string(dir.path().join("vfs/workspace/remote.txt")).unwrap();
        assert_eq!(written, "written in a turn");
        let transcript = within("transcript", agent.transcript()).await.unwrap();
        let results = tool_results(&agent).await;
        assert_eq!(results.len(), 3, "{results:?}");
        assert_eq!(server.requests().len(), 4);
        within("close", agent.close()).await.unwrap();
        runs.push((transcript, results));
    }
    assert_eq!(runs[0], runs[1]);
}

/// A stalled first answer, then the hello answer.
async fn stalled_server() -> ScriptedServer {
    let mut stalled: Vec<Step> = script(HELLO).into_iter().take(3).collect();
    stalled.push(Step::Sleep(Duration::from_secs(600)));
    ScriptedServer::start(vec![("/v1/messages", vec![stalled, script(HELLO)])]).await
}

/// A conversation of `agent`'s, and its turn on the stalled model started and waiting on it.
async fn stalled_turn(
    agent: &Arc<Agent>,
    server: &ScriptedServer,
) -> (
    String,
    tokio::task::JoinHandle<Result<pidroid_core::agent::SubmitOutcome, AgentError>>,
) {
    let id = within("create", agent.create_conversation(None))
        .await
        .unwrap();
    let turn = {
        let (a, id) = (agent.clone(), id.clone());
        tokio::spawn(async move { a.submit("hello", "r1", Some(&id)).await })
    };
    within("model request", async {
        while server.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    (id, turn)
}

/// Phase 4b carry a: Stop aborts the turn through the runtime when it cooperates; the child is
/// kept.
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_turn_in_cooperating_child() {
    use pidroid_core::agent::StopOutcome;
    let server = stalled_server().await;
    let dir = tempfile::tempdir().unwrap();
    let factory = remote();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.runtime_factory = factory.clone();
    let agent = Arc::new(within("start", Agent::start(cfg)).await.unwrap());
    let pid = factory.last_pid().unwrap();
    let (id, turn) = stalled_turn(&agent, &server).await;
    // Longer than Durable's 1000 ms `persistWithinMs`, so the partial reply is kept.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let t0 = Instant::now();
    let stopped = within("stop", agent.stop_turn(&id)).await.unwrap();
    assert_eq!(stopped, StopOutcome::Stopped);
    assert!(
        t0.elapsed() < pidroid_core::agent::STOP_GRACE,
        "{:?}",
        t0.elapsed()
    );
    // The runtime ends an aborted turn with its `Unanswered: aborted` error.
    let res = within("the turn", turn).await.unwrap();
    assert!(
        matches!(&res, Err(AgentError::Runtime(RuntimeError::Js(m))) if m.contains("aborted")),
        "{res:?}"
    );
    assert_eq!(factory.last_pid(), Some(pid));
    assert!(alive(pid));
    // The real feed shows the stop (what the app's `Stopped.` lines read): the run's failure is
    // `aborted`, and the partial reply it cut off is an assistant entry with error `stopped`.
    within("select", agent.select_conversation(&id))
        .await
        .unwrap();
    let mut window = agent.ui_window();
    let w = within("the stopped feed", async {
        loop {
            {
                let w = window.borrow_and_update();
                if let Some(w) = w.as_ref().filter(|w| {
                    w.conversation_id == id
                        && !w.live.busy
                        && w.live.failure.as_deref() == Some("aborted")
                }) {
                    return w.clone();
                }
            }
            window.changed().await.unwrap();
        }
    })
    .await;
    let errors: Vec<_> = w
        .entries
        .iter()
        .flat_map(|e| e.iter())
        .filter_map(|e| match e {
            pidroid_core::ui::conversation::FeedEntry::Assistant { error, .. } => {
                Some(error.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(errors, vec![Some("stopped".to_string())], "{errors:?}");
    // With no turn running, Stop answers at once; an unknown conversation is refused.
    let again = within("stop again", agent.stop_turn(&id)).await.unwrap();
    assert_eq!(again, StopOutcome::Stopped);
    let unknown = within("stop unknown", agent.stop_turn("999")).await;
    assert!(
        matches!(&unknown, Err(AgentError::Runtime(RuntimeError::Js(m))) if m.contains("NotFound")),
        "{unknown:?}"
    );
    assert_eq!(factory.last_pid(), Some(pid));
    let agent = Arc::into_inner(agent).unwrap();
    within("close", agent.close()).await.unwrap();
}

/// Phase 4b carry a (G1): a taken-over child that heartbeats and ignores the Stop is discarded
/// once the turn has not ended within about 10 s: the turn fails `RuntimeRestarted`, the child
/// is killed, and the next call runs in a fresh child.
#[tokio::test(flavor = "multi_thread")]
async fn stop_discards_heartbeating_child() {
    use pidroid_core::agent::{StopOutcome, STOP_GRACE};
    let server = stalled_server().await;
    let dir = tempfile::tempdir().unwrap();
    let factory = hostile("ignore-stop");
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.runtime_factory = factory.clone();
    let agent = Arc::new(within("start", Agent::start(cfg)).await.unwrap());
    let first = factory.last_pid().unwrap();
    let (id, turn) = stalled_turn(&agent, &server).await;
    let t0 = Instant::now();
    let stopped = within("stop", agent.stop_turn(&id)).await.unwrap();
    let took = t0.elapsed();
    assert_eq!(stopped, StopOutcome::Discarded);
    assert!(
        took >= STOP_GRACE && took < STOP_GRACE + Duration::from_secs(5),
        "{took:?}"
    );
    let res = within("the turn", turn).await.unwrap();
    assert!(matches!(res, Err(AgentError::RuntimeRestarted)), "{res:?}");
    gone(first).await;
    within("transcript", agent.transcript()).await.unwrap();
    let second = factory.last_pid().unwrap();
    assert_ne!(first, second, "a fresh child");
    assert!(alive(second));
    let agent = Arc::into_inner(agent).unwrap();
    within("close", agent.close()).await.unwrap();
}

/// Phase 4b Task 4 fix round 1: a turn stopped by discarding its runtime stays stopped. The
/// fresh runtime does not replay it: the model is asked nothing more for it, and the
/// conversation is idle with no answer.
#[tokio::test(flavor = "multi_thread")]
async fn stop_discard_does_not_replay() {
    stop_discard_case(None).await;
}

/// Fix round 2 (review I-1): the failed turn's own restart replaces the discarded runtime
/// before the Stop's restart does (forced by a delay after the kill). That restart aborts the
/// stopped conversation's work too, so nothing is replayed, and the Stop's own restart (a
/// generation already replaced) finds nothing left to do.
#[tokio::test(flavor = "multi_thread")]
async fn stop_discard_turn_restarts_first() {
    stop_discard_case(Some(Duration::from_secs(5))).await;
}

/// [`stop_discard_does_not_replay`], with the Stop's own restart delayed by `delay` after the
/// kill ([`Agent::debug_delay_stop_restart`]): the turn's restart then comes first.
async fn stop_discard_case(delay: Option<Duration>) {
    use pidroid_core::agent::StopOutcome;
    let server = stalled_server().await;
    let dir = tempfile::tempdir().unwrap();
    let factory = hostile("ignore-stop");
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.runtime_factory = factory.clone();
    let agent = Arc::new(within("start", Agent::start(cfg)).await.unwrap());
    agent.debug_delay_stop_restart(delay);
    let first = factory.last_pid().unwrap();
    let (id, turn) = stalled_turn(&agent, &server).await;
    let stop = {
        let (a, id) = (agent.clone(), id.clone());
        tokio::spawn(async move { a.stop_turn(&id).await })
    };
    let res = within("the turn", turn).await.unwrap();
    assert!(matches!(res, Err(AgentError::RuntimeRestarted)), "{res:?}");
    if delay.is_some() {
        // The turn's restart brought up a fresh child while the Stop still waits.
        within("the turn's restart", async {
            while factory.last_pid().is_none_or(|p| p == first) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(!stop.is_finished(), "the Stop restarted first");
    }
    let stopped = within("stop", stop).await.unwrap().unwrap();
    assert_eq!(stopped, StopOutcome::Discarded);
    gone(first).await;
    // The fresh runtime runs whatever Durable left to run.
    within("resume", agent.resume()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    within("resume again", agent.resume()).await.unwrap();
    assert_eq!(server.requests().len(), 1, "the stopped turn was replayed");
    let transcript = within("transcript", agent.transcript_of(Some(&id)))
        .await
        .unwrap();
    assert_eq!(transcript, pairs(&[("user", "hello")]));
    // The conversation reads stopped (its run ended `aborted`), not running.
    within("select", agent.select_conversation(&id))
        .await
        .unwrap();
    let mut window = agent.ui_window();
    within("the stopped state", async {
        loop {
            {
                let w = window.borrow_and_update();
                if let Some(w) = w.as_ref().filter(|w| w.conversation_id == id) {
                    if !w.live.busy
                        && w.live
                            .failure
                            .as_deref()
                            .is_some_and(|f| f.starts_with("aborted"))
                    {
                        return;
                    }
                }
            }
            window.changed().await.unwrap();
        }
    })
    .await;
    assert_eq!(server.requests().len(), 1);
    let agent = Arc::into_inner(agent).unwrap();
    within("close", agent.close()).await.unwrap();
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// The child dies mid-turn: the agent discards the runtime and reopens the Harness in a fresh
/// child, and Durable's restart count goes up by exactly one; the turn then completes once.
#[tokio::test(flavor = "multi_thread")]
async fn child_death_mid_turn_counts_once() {
    let server = stalled_server().await;
    let dir = tempfile::tempdir().unwrap();
    let factory = remote();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.runtime_factory = factory.clone();
    let agent = Arc::new(within("start", Agent::start(cfg)).await.unwrap());
    let before = within("restart_count", agent.restart_count())
        .await
        .unwrap();
    let first = factory.last_pid().unwrap();
    let a = agent.clone();
    let turn = tokio::spawn(async move { a.submit("hello", "r1", None).await });
    within("model request", async {
        while server.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // Longer than Durable's 1000 ms `persistWithinMs`, so the partial stream is committed.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(factory.kill_runtime_child());
    gone(first).await;
    let res = within("in-flight submit", turn).await.unwrap();
    assert!(
        matches!(res, Err(AgentError::RuntimeRestarted)),
        "in-flight submit: {res:?}"
    );
    let second = factory.last_pid().unwrap();
    assert_ne!(first, second, "a fresh child");
    let after = within("restart_count", agent.restart_count())
        .await
        .unwrap();
    assert_eq!(after, before + 1, "restarts {before} -> {after}");
    within("resume", agent.resume()).await.unwrap();
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    assert_eq!(server.requests().len(), 2);
    let agent = Arc::into_inner(agent).expect("the turn let go of the agent");
    within("close", agent.close()).await.unwrap();
}

/// Decision 4 and Task 12 carry (b): the child dies with no task in flight. The agent notices
/// the death itself and reopens the Harness in a fresh child before any call finds it dead, so
/// the next call just works, and the restart count does not move. A second death within
/// `IDLE_RESTART_GAP` is left to the next call, which finds it and restarts.
#[tokio::test(flavor = "multi_thread")]
async fn child_death_idle_restarts_promptly() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let factory = remote();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.runtime_factory = factory.clone();
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let before = within("restart_count", agent.restart_count())
        .await
        .unwrap();
    let first = factory.last_pid().unwrap();
    assert!(factory.kill_runtime_child());
    gone(first).await;
    // No call: the death alone brings up a fresh child.
    within("a fresh child without a call", async {
        while factory.last_pid().is_none_or(|p| p == first) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let second = factory.last_pid().unwrap();
    // The next call reaches the fresh runtime: nothing to report.
    let after = within("restart_count", agent.restart_count())
        .await
        .unwrap();
    assert_eq!(after, before, "an idle death is no restart");
    assert_eq!(factory.last_pid(), Some(second), "one fresh child, not two");
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    // A second death inside the gap is left to the next call, which finds it and restarts.
    assert!(factory.kill_runtime_child());
    gone(second).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        factory.last_pid().is_none_or(|p| p == second),
        "no second restart without a call"
    );
    let res = within("restart_count", agent.restart_count()).await;
    assert!(
        matches!(res, Err(AgentError::RuntimeRestarted)),
        "first call after the second death: {res:?}"
    );
    let third = factory.last_pid().unwrap();
    assert_ne!(third, second, "a fresh child");
    within("close", agent.close()).await.unwrap();
}

/// Spawns through the wrapped factory, holding every spawn while the gate is shut.
struct Gated {
    shut: Mutex<bool>,
    opened: Condvar,
    inner: Arc<RemoteFactory>,
}

impl Gated {
    fn set_shut(&self, shut: bool) {
        *self.shut.lock().unwrap() = shut;
        self.opened.notify_all();
    }
}

impl RuntimeFactory for Gated {
    fn chunks_in_core(&self) -> bool {
        self.inner.chunks_in_core()
    }

    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        drop(
            self.opened
                .wait_while(self.shut.lock().unwrap(), |shut| *shut)
                .unwrap(),
        );
        self.inner.spawn(limits, host, modules)
    }
}

/// The runtime alone dies while a call's fetch waits on its card (the broker, with the call's
/// token and input, lives on), and the card is allowed once before another runtime is up. The
/// rerun's gate pass leaves the lease unopened; its identical fetch opens it and runs, with no
/// second card.
#[tokio::test(flavor = "multi_thread")]
async fn rerun_after_runtime_death_runs_on_the_answer_given_while_down() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[approvals::fetcher("safe")]);
    let (model, pages) = approvals::fetcher_servers().await;
    let factory = remote();
    let gated = Arc::new(Gated {
        shut: Mutex::new(false),
        opened: Condvar::new(),
        inner: factory.clone(),
    });
    let mut cfg = approvals::fetcher_config(dir.path(), &model, &pages);
    cfg.runtime_factory = gated.clone();
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    let card = approvals::submit_parks_on_card(&agent).await;

    gated.set_shut(true);
    let first = factory.last_pid().unwrap();
    assert!(factory.kill_runtime_child());
    gone(first).await;
    ApprovalChannel::offline(approvals::offline_broker(dir.path()))
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    assert!(pages.requests().is_empty());
    gated.set_shut(false);

    // The first call may be the one that finds the runtime dead.
    within("resume", async {
        loop {
            match agent.resume().await {
                Err(AgentError::RuntimeRestarted) => {}
                Ok(wake) if !wake.active && !wake.waiting_on_user => break,
                Ok(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                Err(e) => panic!("resume: {e}"),
            }
        }
    })
    .await;
    assert_eq!(pages.requests().len(), 1);
    let results = tool_results(&agent).await;
    assert!(results.iter().any(|t| t == "200 hello page"), "{results:?}");
    assert_eq!(approvals::approval_rows(dir.path()), 1, "no second card");
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// The runtime's death at the agent's own close (or a restart's) is no crash: the agent starts
/// no other runtime for it.
#[tokio::test(flavor = "multi_thread")]
async fn close_restarts_nothing() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let spawns = Arc::new(AtomicUsize::new(0));
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.runtime_factory = Arc::new(Counted(spawns.clone(), remote()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        spawns.load(Ordering::SeqCst),
        1,
        "a runtime started after the close"
    );
}

/// Counts spawns (the wrapped factory may fail them).
struct Counted(Arc<AtomicUsize>, Arc<RemoteFactory>);

impl RuntimeFactory for Counted {
    fn chunks_in_core(&self) -> bool {
        self.1.chunks_in_core()
    }

    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        self.1.spawn(limits, host, modules)
    }
}

/// A runtime child that cannot start (no binary; a child that exits at once) fails the agent's
/// start: nothing falls back to an in-process runtime.
#[tokio::test(flavor = "multi_thread")]
async fn remote_spawn_failure_does_not_start_agent() {
    let missing = Arc::new(RemoteFactory::new(Arc::new(DesktopSpawner::new(
        "/nonexistent/pidroid-runtime",
    ))));
    let exits = Arc::new(RemoteFactory::new(Arc::new(
        spawner().debug_args(&["no-such-mode"]),
    )));
    for factory in [missing, exits] {
        let dir = tempfile::tempdir().unwrap();
        let spawns = Arc::new(AtomicUsize::new(0));
        let mut cfg = test_config(dir.path(), "http://127.0.0.1:9");
        cfg.runtime_factory = Arc::new(Counted(spawns.clone(), factory));
        let res = within("start", Agent::start(cfg)).await;
        let err = res
            .err()
            .expect("the agent started without its runtime child");
        assert!(
            err.to_string()
                .contains("the runtime child could not start"),
            "{err}"
        );
        assert_eq!(spawns.load(Ordering::SeqCst), 1, "one attempt, no fallback");
        assert!(!thread_alive("pidroid-js"), "an in-process runtime started");
    }
}

/// This process's resident memory, in bytes.
fn rss() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb: usize = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap();
    kb * 1024
}

/// `h`: never answers (and takes buffers).
fn stuck_host() -> HostTable {
    let f: pidroid_core::runtime::HostFn = Arc::new(|_| futures::future::pending().boxed());
    HashMap::from([("h".to_string(), f)])
}

/// `h`: answers 1 MiB at once.
fn big_reply_host() -> HostTable {
    HashMap::from([(
        "h".to_string(),
        json_host_fn(|_: String| async move { Ok(format!("\"{}\"", "x".repeat(MIB))) }.boxed()),
    )])
}

/// Many runtime calls at once (as `deliverApproval` and `waitingChanged` run during a turn) reach
/// the child in id order: every one answers, and the child is the same live process after.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_requests_keep_the_child() {
    let factory = remote();
    let rt = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    rt.load_module(
        "m",
        "export async function f(x){ const [r] = await __host.h(JSON.stringify(x)); return JSON.parse(r) }".into(),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    for round in 0..5 {
        let calls: Vec<_> = (0..200)
            .map(|i| {
                let rt = rt.clone();
                tokio::spawn(async move { rt.call("m", "f", format!("[{i}]").into()).await })
            })
            .collect();
        for (i, call) in calls.into_iter().enumerate() {
            let out = within("call", call).await.unwrap();
            assert_eq!(out.map(|m| m.json), Ok(i.to_string()), "round {round}");
        }
    }
    assert!(alive(pid));
    assert_eq!(factory.last_pid(), Some(pid));
    assert_eq!(rt.limit_culprit(), None);
    rt.shutdown().await;
}

/// A child that never reads its replies is killed at the core's write-queue caps, and the core's
/// memory stays bounded.
#[tokio::test(flavor = "multi_thread")]
async fn child_not_reading_replies_kills() {
    let case = "host-flood";
    let before = rss();
    let factory = hostile(case);
    let rt = factory
        .spawn(
            limits(64 * MIB, 2000),
            big_reply_host(),
            Arc::new(NoModules),
        )
        .unwrap();
    let pid = factory.last_pid().unwrap();
    let t0 = Instant::now();
    let res = within(case, rt.call("m", "f", "[]".into())).await;
    assert_eq!(res, Err(RuntimeError::Poisoned), "{case}");
    assert!(
        t0.elapsed() < Duration::from_secs(8),
        "{case}: {:?}",
        t0.elapsed()
    );
    gone(pid).await;
    let grew = rss().saturating_sub(before);
    assert!(grew < 400 * MIB, "{case}: the core grew {} MiB", grew / MIB);
    rt.shutdown().await;
}

/// Phase 4b Task 4 carry b (G7): a hostile child's flood of host calls the core cannot finish
/// (here they never answer) meets backpressure, not a kill: past the caps
/// ([`MAX_HOST_CALLS`](pidroid_core::runtime_child::MAX_HOST_CALLS),
/// [`MAX_HOST_BYTES`](pidroid_core::runtime_child::MAX_HOST_BYTES)) the core stops
/// reading the child's pipe, so its memory stays bounded however long the child writes; the
/// stall is the core's own, so the silence wall does not kill the child for it. The child stays
/// stuck behind its pipe until the runtime is shut down, which kills it.
async fn flood_held_back(case: &str) {
    let before = rss();
    let factory = hostile(case);
    let rt = factory
        .spawn(limits(64 * MIB, 2000), stuck_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    let call = {
        let rt = rt.clone();
        tokio::spawn(async move { rt.call("m", "f", "[]".into()).await })
    };
    // Past the silence wall (`MIN_REMOTE_WALL`, 10 s), still held back, not killed.
    tokio::time::sleep(pidroid_core::runtime_child::MIN_REMOTE_WALL + Duration::from_secs(2)).await;
    assert!(!call.is_finished(), "{case}: the call ended");
    assert!(alive(pid), "{case}: the child was killed");
    let grew = rss().saturating_sub(before);
    assert!(grew < 400 * MIB, "{case}: the core grew {} MiB", grew / MIB);
    within("shutdown", rt.shutdown()).await;
    gone(pid).await;
    assert_eq!(
        within("the call", call).await.unwrap(),
        Err(RuntimeError::Poisoned)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn host_call_flood_held_back() {
    flood_held_back("host-flood").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn host_call_bytes_flood_held_back() {
    flood_held_back("host-flood-big").await;
}

/// Phase 4b Task 4 carry b (G7): honest JS sends more host-call bytes at once than
/// `MAX_HOST_BYTES` (eight calls at the 32 MiB message cap, as `Promise.all` of large writes
/// does): the core holds the later ones back until earlier ones finish; every call answers and
/// the child is the same live process after.
#[tokio::test(flavor = "multi_thread")]
async fn honest_max_size_host_calls_not_killed() {
    let host: HostTable = HashMap::from([(
        "h".to_string(),
        Arc::new(|m: Message| {
            async move {
                // Slow enough that all of them would be in flight at once.
                tokio::time::sleep(Duration::from_secs(2)).await;
                let n: usize = m.bufs.iter().map(Vec::len).sum();
                Ok(Message::json(n.to_string()))
            }
            .boxed()
        }) as pidroid_core::runtime::HostFn,
    )]);
    let factory = remote();
    let rt = factory
        .spawn(limits(256 * MIB, 4000), host, Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    let size = (pidroid_core::runtime::MAX_CALL_BYTES - 1024) / MIB * MIB;
    let calls = 8;
    assert!(calls * size > pidroid_core::runtime_child::MAX_HOST_BYTES);
    rt.load_module(
        "m",
        format!(
            "export async function f(){{
               const b = new Uint8Array({size});
               const all = await Promise.all(Array.from({{ length: {calls} }}, () => __host.h('[]', [b])));
               return all.map(([j]) => JSON.parse(j));
             }}"
        ),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    let out = within("f", rt.call("m", "f", "[]".into())).await.unwrap();
    assert_eq!(out.json, json!(vec![size; calls]).to_string());
    assert!(alive(pid));
    assert_eq!(factory.last_pid(), Some(pid));
    rt.shutdown().await;
}

/// A host function that panics answers the JS call with an error, and the runtime goes on.
#[tokio::test(flavor = "multi_thread")]
async fn panicking_host_function_answers_error() {
    let host: HostTable = HashMap::from([(
        "h".to_string(),
        json_host_fn(|_: String| async move { panic!("boom") }.boxed()),
    )]);
    let rt = remote()
        .spawn(limits(64 * MIB, 2000), host, Arc::new(NoModules))
        .unwrap();
    rt.load_module(
        "m",
        "export async function f(){ try { await __host.h('[]'); return 'answered' } catch (e) { return String(e) } }".into(),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    let out = within("f", rt.call("m", "f", "[]".into())).await.unwrap();
    assert!(out.json.contains("host function failed"), "{}", out.json);
    assert_eq!(rt.call("m", "f", "[]".into()).await.unwrap().json, out.json);
    rt.shutdown().await;
}

/// A culprit the child names that is no extension this runtime loaded counts as no culprit.
#[tokio::test(flavor = "multi_thread")]
async fn foreign_culprit_is_no_culprit() {
    let rt = hostile("foreign-culprit")
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let err = within("f", rt.call("m", "f", "[]".into()))
        .await
        .unwrap_err();
    assert_eq!(err, RuntimeError::CpuBudgetExceeded);
    assert_eq!(rt.limit_culprit(), Some(None));
    rt.shutdown().await;
}

/// A cancelled request leaves nothing in flight: its (longer) wall no longer delays the kill of a
/// silent child.
#[tokio::test(flavor = "multi_thread")]
async fn cancelled_request_leaves_no_wall() {
    let factory = hostile("silent");
    let lim = RuntimeLimits {
        trusted_load_slice: Duration::from_secs(8),
        ..limits(64 * MIB, 100)
    };
    let rt = factory
        .spawn(lim, echo_host(), Arc::new(NoModules))
        .unwrap();
    let load = rt.load_bytecode("agent", Vec::new(), Trust::Bundled);
    assert!(tokio::time::timeout(Duration::from_millis(200), load)
        .await
        .is_err());
    let t0 = Instant::now();
    let res = within("silent call", rt.call("m", "f", "[]".into())).await;
    assert_eq!(res, Err(RuntimeError::Poisoned));
    assert!(
        t0.elapsed() < Duration::from_secs(14),
        "killed after {:?}",
        t0.elapsed()
    );
    rt.shutdown().await;
}

/// The child's reply to a request the core cancelled is dropped, not a breach: the runtime goes
/// on (the agent's close cancels its background calls this way).
#[tokio::test(flavor = "multi_thread")]
async fn cancelled_request_reply_is_dropped() {
    let factory = remote();
    let rt = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    rt.load_module(
        "m",
        "export async function wait(ms){ await new Promise(r => setTimeout(r, ms)); return ms }"
            .into(),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    let call = rt.call("m", "wait", "[300]".into());
    assert!(tokio::time::timeout(Duration::from_millis(50), call)
        .await
        .is_err());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(rt.call("m", "wait", "[1]".into()).await.unwrap().json, "1");
    assert!(alive(pid));
    rt.shutdown().await;
}

/// A write the child cannot take (it closed its input) kills it at once, not at the wall.
#[tokio::test(flavor = "multi_thread")]
async fn failed_write_kills() {
    let factory = hostile("close-stdin");
    let rt = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    within("the child's stdin closing", async {
        while Path::new(&format!("/proc/{pid}/fd/0")).exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let t0 = Instant::now();
    let res = within("call", rt.call("m", "f", "[]".into())).await;
    assert_eq!(res, Err(RuntimeError::Poisoned));
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    gone(pid).await;
    rt.shutdown().await;
}

/// The processes in process group `pgid`.
fn group_members(pgid: u32) -> Vec<u32> {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
                // Fields after the command's closing parenthesis: state, ppid, pgrp.
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().nth(2)?.parse::<u32>().ok())
                    == Some(pgid)
            })
        })
        .collect()
}

/// Shutdown kills the child's whole process group: a grandchild holding the child's output
/// cannot keep the core's reader (and so the shutdown) waiting.
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_kills_the_process_group() {
    let factory = hostile("fork-hold");
    let rt = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    within("the grandchild", async {
        while group_members(pid).len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let t0 = Instant::now();
    tokio::time::timeout(Duration::from_secs(10), rt.shutdown())
        .await
        .expect("shutdown waited on the grandchild");
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    within("the group's death", async {
        while !group_members(pid).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// A child built with another Pi Durable version than the core's (an APK whose libraries come
/// from two builds) is refused at start: the spawn fails naming both builds, and the child is
/// killed and reaped.
#[tokio::test(flavor = "multi_thread")]
async fn wrong_build_refuses_start() {
    let factory = hostile("wrong-build");
    let err = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .err()
        .expect("the start fails");
    let RuntimeError::Js(e) = &err else {
        panic!("{err:?}")
    };
    assert!(e.contains("0.0.0-other"), "{e}");
    assert!(e.contains(pidroid_runtime::bundle::DURABLE_VERSION), "{e}");
    assert!(e.contains("reinstall PiDroid"), "{e}");
    gone(factory.last_pid().expect("the desktop child's pid")).await;
}

/// A child that refuses to start leaves nothing behind: the spawn fails, the child is killed, the
/// writer thread ends, and the runtime (with its host functions) is dropped.
#[tokio::test(flavor = "multi_thread")]
async fn failed_start_releases_everything() {
    let factory = hostile("bad-start");
    let marker = Arc::new(());
    let held = marker.clone();
    let f: pidroid_core::runtime::HostFn = Arc::new(move |_| {
        let _ = &held;
        futures::future::pending().boxed()
    });
    let host = HashMap::from([("h".to_string(), f)]);
    let err = factory
        .spawn(limits(64 * MIB, 2000), host, Arc::new(NoModules))
        .err()
        .expect("the start fails");
    assert!(
        matches!(&err, RuntimeError::Js(e) if e.starts_with("the runtime child could not start")),
        "{err:?}"
    );
    let pid = factory.last_pid();
    within("the release", async {
        while !factory.last_released()
            || thread_alive("pidroid-rt-out")
            || thread_alive("pidroid-rt-in")
            || Arc::strong_count(&marker) > 1
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    if let Some(pid) = pid {
        gone(pid).await;
    }
}

/// Over `MAX_CANCELLED` cancelled requests awaiting a (silent) child kill it: the set of
/// cancelled ids cannot grow without bound.
#[tokio::test(flavor = "multi_thread")]
async fn too_many_cancelled_requests_kill() {
    let factory = hostile("silent");
    let rt = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    for n in 0..=pidroid_core::runtime_child::MAX_CANCELLED {
        assert!(
            rt.call("m", "f", "[]".into()).now_or_never().is_none(),
            "{n}"
        );
        // Paced so the queue to the child (which reads) never nears its own cap.
        if n % 256 == 255 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    gone(pid).await;
    assert_eq!(
        rt.call("m", "f", "[]".into()).await,
        Err(RuntimeError::Poisoned)
    );
    rt.shutdown().await;
}

/// A reply that comes while its request is being cancelled is dropped, never taken for a reply
/// to a request not in flight: with a pause inside each cancellation (test hook), cancellations
/// raced against replies never kill the child.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_racing_reply_keeps_the_child() {
    let factory = remote();
    factory.debug_cancel_delay(Duration::from_millis(30));
    let rt = factory
        .spawn(limits(64 * MIB, 2000), echo_host(), Arc::new(NoModules))
        .unwrap();
    let pid = factory.last_pid().unwrap();
    rt.load_module(
        "m",
        "export async function wait(ms){ await new Promise(r => setTimeout(r, ms)); return ms }"
            .into(),
        Trust::Untrusted,
    )
    .await
    .unwrap();
    for i in 0..40u64 {
        let ms = i % 4;
        // The reply comes within the cancellation's pause.
        let call = rt.call("m", "wait", format!("[{ms}]").into());
        let _ = tokio::time::timeout(Duration::from_micros(200 * (i % 5)), call).await;
        assert_eq!(
            within("call", rt.call("m", "wait", "[0]".into()))
                .await
                .map(|m| m.json),
            Ok("0".to_string()),
            "round {i}"
        );
    }
    assert!(alive(pid));
    rt.shutdown().await;
}

/// Phase 4 Task 11's desktop cross-check of the emulator's `perf` `turn_times` (a record, not a
/// gate): turn T (200 chunks, three tool calls, 100 chunks) and the long-reply turn (2,000
/// chunks), 5 ms apart, A B A B in process and in a child, `PIDROID_PERF_TURNS` (default 10)
/// turns of each per block, against the mock model. Prints each block's pooled numbers. Run
/// with `cargo nextest run -p pidroid-core --features test-hooks --test integration
/// --run-ignored only runtime_remote::turn_times_cross_check --no-capture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement (Phase 4 Task 11), run by hand"]
async fn turn_times_cross_check() {
    use pidroid_core::perf::{
        block_json, perf_conversation, probe_config, run_turns, SwitchFactory, TurnSpec,
    };
    let turns: usize = std::env::var("PIDROID_PERF_TURNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let mock = test_support::mock_provider::MockProvider::start(0).unwrap();
    let factory = Arc::new(SwitchFactory::new(remote()));
    let specs = [
        (
            "T",
            TurnSpec {
                first: 200,
                closing: 100,
                gap_ms: 5,
            },
        ),
        (
            "long",
            TurnSpec {
                first: 2000,
                closing: 0,
                gap_ms: 5,
            },
        ),
    ];
    for (round, remote_on) in [false, true, false, true].into_iter().enumerate() {
        factory.select(remote_on);
        let dir = tempfile::tempdir().unwrap();
        let cfg = probe_config(
            &dir.path().join("agent"),
            Some(&mock.origin()),
            factory.clone(),
        )
        .unwrap();
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        let conversation = perf_conversation(&agent).await.unwrap();
        for (kind, spec) in specs {
            let times = run_turns(
                &agent,
                &mock,
                factory.stats(),
                &conversation,
                &format!("{round}-{kind}"),
                spec,
                turns,
            )
            .await
            .unwrap();
            let mut block = block_json(&times, remote_on);
            block.as_object_mut().unwrap().remove("turns");
            let mode = if remote_on { "remote" } else { "in-process" };
            println!("TURN_TIMES round={round} mode={mode} kind={kind} {block}");
        }
        within("close", agent.close()).await.unwrap();
    }
}

/// A Stop that has to discard the runtime withdraws what waits behind the reply and hands each message back once.
#[tokio::test(flavor = "multi_thread")]
async fn stop_discard_hands_waiting_messages_back_once() {
    use pidroid_core::agent::StopOutcome;
    use pidroid_core::app::{App, AppConfig, AppStatus};
    use pidroid_core::ui::api::types::UiDraft;
    let server = stalled_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.runtime_factory = hostile("ignore-stop");
    let app = App::new(AppConfig::new(
        cfg,
        pidroid_core::waker::RecordingPlatform::new(),
    ));
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let mut live = app.watch_live();
    let send = |text: &'static str| {
        let app = app.clone();
        tokio::spawn(async move { app.submit_composer("2", text, vec![], None, None).await })
    };
    let first = send("first");
    within("busy", live.wait_for(|l| l.busy)).await.unwrap();
    let second = send("second");
    within("second waits", live.wait_for(|l| l.waiting.len() == 1))
        .await
        .unwrap();
    let stopped = within("stop", app.stop_turn("2")).await.unwrap();
    assert_eq!(stopped, StopOutcome::Discarded);
    for turn in [first, second] {
        let _ = within("a send ends", turn).await.unwrap();
    }
    let back = within("returned", async {
        loop {
            let back = app.returned_sends("2").await.unwrap();
            if !back.is_empty() {
                return back;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert_eq!(
        back.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        ["second"]
    );
    let draft = UiDraft {
        text: "second".into(),
        ..UiDraft::default()
    };
    let ids = back.iter().map(|s| s.id.clone()).collect();
    within("taken", app.take_returned("2", draft.clone(), ids))
        .await
        .unwrap();
    assert!(app.returned_sends("2").await.unwrap().is_empty());
    assert_eq!(app.composer_draft("2").await.unwrap(), Some(draft));
    within("shutdown", app.shutdown()).await.unwrap();
}
