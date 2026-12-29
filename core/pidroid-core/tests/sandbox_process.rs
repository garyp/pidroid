//! Phase 4 Task 5 (W1 Part A): `ProcessSandbox` runs each sandbox job in a `pidroid-runtime`
//! child process, answers its imports over `wire` frames, kills it at the wall, and treats
//! every frame from it as hostile.
//!
//! Needs the child binary built first (F10): `cargo build -p pidroid-runtime --bins --features
//! pidroid-runtime/test-hooks` (the hostile modes are test hooks).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use pidroid_core::convert::ChildRunner;
use pidroid_core::ext::{read_draft, ExtTests, Snapshot, TestError, TranspileCache};
use pidroid_core::runtime::{
    HostFn, HostTable, Message, ModuleCode, ModuleSource, SandboxError, SandboxJob, SandboxLimits,
    SandboxRuntime,
};
use pidroid_core::runtime_child::{
    ChildKind, ChildProcess, DesktopSpawner, ProcessSandbox, RuntimeSpawner, NO_HOST_FUNCTIONS,
    STOPPED_UNEXPECTEDLY,
};
use pidroid_runtime::wire::{
    read_frame, read_message, write_frame, write_message, SandboxChild, SandboxCore, WireModule,
    WireSandboxError, MAX_FRAME_BYTES,
};
use proptest::prelude::*;
use serde_json::json;

/// Resolves and serves modules from two maps; `load` of a name in `bytecode` answers bytecode.
struct MapModules {
    resolve: HashMap<(String, String), String>,
    sources: HashMap<String, String>,
    bytecode: Vec<String>,
}

impl ModuleSource for MapModules {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        self.resolve
            .get(&(base.to_string(), name.to_string()))
            .cloned()
            .ok_or_else(|| format!("map refuses {name} from {base}"))
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        if self.bytecode.iter().any(|b| b == name) {
            return Ok(ModuleCode::Bytecode(b"not bytecode at all"));
        }
        self.sources
            .get(name)
            .cloned()
            .map(ModuleCode::Source)
            .ok_or_else(|| format!("map has no source for {name}"))
    }
}

/// A job calling `main` of module `m` (source `src`) with `args`, without the bundle.
fn job(src: &str, args: &str) -> SandboxJob {
    SandboxJob {
        host: HostTable::new(),
        modules: Arc::new(MapModules {
            resolve: HashMap::new(),
            sources: [("m".to_string(), src.to_string())].into(),
            bytecode: Vec::new(),
        }),
        bundle: None,
        module: "m".into(),
        export: "main".into(),
        args: Message::json(args),
        limits: SandboxLimits::default(),
    }
}

fn sandbox() -> ProcessSandbox {
    ProcessSandbox::new(Arc::new(DesktopSpawner::beside_current_exe()))
}

/// A sandbox whose children run `pidroid-runtime hostile <case>`.
fn hostile(case: &str) -> ProcessSandbox {
    ProcessSandbox::new(Arc::new(
        DesktopSpawner::beside_current_exe().debug_args(&["hostile", case]),
    ))
}

/// The names of this process's threads.
fn thread_names() -> Vec<String> {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("comm")).ok())
        .map(|n| n.trim().to_string())
        .collect()
}

/// Whether process `pid` still exists (a zombie counts: it is not reaped).
fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Rust runs the job in another process: the engine's thread is never in this one.
#[tokio::test]
async fn job_runs_in_child() {
    let sb = Arc::new(sandbox());
    let src = "export function main(a) { const t = Date.now(); while (Date.now() - t < 1000) {} return a * 2; }";
    let run = tokio::spawn({
        let sb = sb.clone();
        async move { sb.run(job(src, "[21]")).await }
    });
    let mut checked = 0;
    while !run.is_finished() {
        let names = thread_names();
        assert!(
            !names.iter().any(|n| n == "pidroid-sandbox"),
            "the sandbox's engine thread is in the core: {names:?}"
        );
        checked += 1;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        checked > 10,
        "the run was too short to watch ({checked} checks)"
    );
    assert_eq!(run.await.unwrap(), Ok(Message::json("42")));
    let pid = sb.last_pid().expect("a child ran the job");
    assert_ne!(pid, std::process::id());
    assert!(!alive(pid), "the child outlived its job");
}

/// The frames are the child's only way to the core, so what the child's libraries print to stdout
/// must not reach them.
#[tokio::test]
async fn a_print_in_the_child_does_not_break_the_frames() {
    let sb = ProcessSandbox::new(Arc::new(
        DesktopSpawner::beside_current_exe().debug_args(&["sandbox", "print"]),
    ));
    let src = "export function main() { return 1; }";
    assert_eq!(sb.run(job(src, "[]")).await, Ok(Message::json("1")));
}

/// Rust refuses a job with host functions before starting a child.
#[tokio::test]
async fn host_job_refused() {
    let f: HostFn =
        Arc::new(|_m: Message| futures::future::ready(Ok(Message::json("null"))).boxed());
    let mut j = job("export const main = () => 1;", "[]");
    j.host = HashMap::from([("f".to_string(), f)]);
    let sb = sandbox();
    assert_eq!(
        sb.run(j).await,
        Err(SandboxError::Start(NO_HOST_FUNCTIONS.into()))
    );
    assert_eq!(sb.last_pid(), None);
}

/// Rust kills a child that runs past the wall, and reaps it before `run` returns.
#[tokio::test]
async fn wall_kills_child() {
    let mut spin = job("export function main() { for (;;) {} }", "[]");
    spin.limits.runtime.cpu_slice = Duration::from_secs(60);
    spin.limits.wall = Duration::from_secs(2);
    let sb = sandbox();
    let t0 = Instant::now();
    assert_eq!(sb.run(spin).await, Err(SandboxError::TimedOut(2)));
    assert!(t0.elapsed() < Duration::from_secs(4), "{:?}", t0.elapsed());
    assert!(
        !alive(sb.last_pid().unwrap()),
        "the child outlived the wall"
    );
}

fn converter() -> Arc<ChildRunner> {
    Arc::new(ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert")))
}

/// Extension `name` 1.0.0 with a trivial entry and `test_ts` as its `pidroid.test`.
fn inline(name: &str, test_ts: &str) -> Snapshot {
    let pkg = json!({
        "name": name,
        "version": "1.0.0",
        "pidroid": {"extensions": ["./index.ts"], "test": "./test.ts"},
    });
    let index = format!(
        "import {{ defineExtension }} from \"@earendil-works/pi-durable\";\nexport const E = defineExtension({{ name: \"{name}\" }});\n"
    );
    Snapshot {
        files: [
            (
                "package.json".to_string(),
                serde_json::to_vec(&pkg).unwrap(),
            ),
            ("index.ts".to_string(), index.into_bytes()),
            ("test.ts".to_string(), test_ts.as_bytes().to_vec()),
        ]
        .into_iter()
        .collect(),
    }
}

/// Rust refuses a report over `MAX_REPORT_BYTES` that crossed the pipe from the child.
#[tokio::test]
async fn report_cap_enforced() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Arc::new(TranspileCache::new(dir.path().join("ext-js"), converter()));
    let tests = ExtTests::new(
        Arc::new(sandbox()),
        cache,
        pidroid_core::jsbuild::test_support::base_code()
            .expect("the base builds")
            .clone(),
    );
    let big = inline(
        "big-report",
        // The runner keeps 300 characters of a name: 7,000 of them are over 2 MiB of report.
        "import { it } from \"vitest\";\nfor (let i = 0; i < 7_000; i++) it(`case ${i} `.padEnd(300, \"x\"), () => {});\n",
    );
    let res = tokio::time::timeout(Duration::from_secs(60), tests.run(&big))
        .await
        .unwrap();
    assert_eq!(
        res,
        Err(TestError::Failed(
            "its tests reported too much output".into()
        ))
    );
    // The same runner passes a small suite through the child.
    let small = read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime-js/agent-docs/examples/extensions/fetch-page"),
    )
    .unwrap();
    let report = tests.run(&small).await.unwrap();
    assert!(report.ok(), "{report:?}");
}

/// The child refuses bytecode that names nothing it was sent: the core supplies every chunk.
#[tokio::test]
async fn bytecode_name_unknown_refused() {
    let src = "import { x } from \"./b\";\nexport const main = () => x;";
    let mut j = job(src, "[]");
    j.modules = Arc::new(MapModules {
        resolve: [(("m".to_string(), "./b".to_string()), "b".to_string())].into(),
        sources: [("m".to_string(), src.to_string())].into(),
        bytecode: vec!["b".into()],
    });
    match sandbox().run(j).await {
        Err(SandboxError::Js(e)) => assert!(e.contains("holds no bytecode named b"), "{e}"),
        other => panic!("{other:?}"),
    }
}

/// The child refuses an import name too long for a frame, instead of breaking the protocol.
#[tokio::test]
async fn long_import_name_is_a_js_error() {
    let src = "export async function main() { try { await import(\"x\".repeat(100_000)); } catch (e) { return String(e.message); } }";
    let out = sandbox().run(job(src, "[]")).await.unwrap();
    assert!(
        out.json.contains("a module name is too long"),
        "{}",
        out.json
    );
}

/// Runs a job on a hostile child; the outcome, how long it took and whether the child is gone.
async fn run_hostile(
    case: &str,
    wall: Duration,
) -> (Result<Message, SandboxError>, Duration, bool) {
    let sb = hostile(case);
    let mut j = job("export const main = () => 1;", "[]");
    j.limits.wall = wall;
    let t0 = Instant::now();
    let res = sb.run(j).await;
    let took = t0.elapsed();
    (res, took, !alive(sb.last_pid().expect("a child started")))
}

fn stopped() -> Result<Message, SandboxError> {
    Err(SandboxError::Start(STOPPED_UNEXPECTEDLY.into()))
}

/// Rust kills a child that stops in the middle of a frame, at the job's wall.
#[tokio::test]
async fn child_stalls_mid_frame_killed() {
    let (res, took, gone) = run_hostile("stall-mid-frame", Duration::from_secs(2)).await;
    assert_eq!(res, Err(SandboxError::TimedOut(2)));
    assert!(took < Duration::from_secs(4), "{took:?}");
    assert!(gone, "the stalled child is still there");
}

/// Rust fails the job when the child's output ends inside a frame.
#[tokio::test]
async fn child_eof_mid_frame() {
    let (res, took, gone) = run_hostile("eof-mid-frame", Duration::from_secs(30)).await;
    assert_eq!(res, stopped());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(gone);
}

/// Rust kills the child on a frame length over the cap, without waiting for its bytes.
#[tokio::test]
async fn oversize_frame_kills() {
    let (res, took, gone) = run_hostile("oversize-frame", Duration::from_secs(30)).await;
    assert_eq!(res, stopped());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(gone, "the child is still there");
}

/// Rust kills the child on a request id it already answered, and on a request with buffers.
#[tokio::test]
async fn out_of_protocol_requests_kill() {
    for case in ["reused-id", "request-with-buffers"] {
        let (res, took, gone) = run_hostile(case, Duration::from_secs(30)).await;
        assert_eq!(res, stopped(), "{case}");
        assert!(took < Duration::from_secs(5), "{case}: {took:?}");
        assert!(gone, "{case}: the child is still there");
    }
}

fn wire_module() -> impl Strategy<Value = WireModule> {
    prop_oneof![
        ".{0,64}".prop_map(WireModule::Source),
        ".{0,16}".prop_map(|name| WireModule::Bytecode { name }),
    ]
}

fn core_msg() -> impl Strategy<Value = SandboxCore> {
    prop_oneof![
        (
            ".{0,16}",
            ".{0,16}",
            ".{0,64}",
            any::<u32>(),
            proptest::option::of(proptest::collection::vec(".{0,8}", 0..3)),
            any::<u64>(),
            any::<u64>(),
            any::<u64>()
        )
            .prop_map(
                |(
                    module,
                    export,
                    args_json,
                    arg_bufs,
                    bundle,
                    heap_bytes,
                    cpu_slice_ms,
                    trusted_load_ms,
                )| {
                    SandboxCore::Job {
                        module,
                        export,
                        args_json,
                        arg_bufs,
                        bundle,
                        heap_bytes,
                        cpu_slice_ms,
                        trusted_load_ms,
                    }
                }
            ),
        (
            any::<u64>(),
            prop::result::maybe_ok(wire_module(), ".{0,16}")
        )
            .prop_map(|(id, result)| SandboxCore::ModuleReply { id, result }),
        (any::<u64>(), prop::result::maybe_ok(".{0,16}", ".{0,16}"))
            .prop_map(|(id, result)| SandboxCore::Resolved { id, result }),
    ]
}

fn child_msg() -> impl Strategy<Value = SandboxChild> {
    let err = prop_oneof![
        Just(WireSandboxError::Limit),
        any::<u64>().prop_map(WireSandboxError::TimedOut),
        ".{0,16}".prop_map(WireSandboxError::Js),
    ];
    prop_oneof![
        (any::<u64>(), ".{0,16}", ".{0,16}").prop_map(|(id, base, name)| SandboxChild::Resolve {
            id,
            base,
            name
        }),
        (any::<u64>(), ".{0,16}").prop_map(|(id, name)| SandboxChild::Load { id, name }),
        prop::result::maybe_ok(".{0,64}", err).prop_map(|result| SandboxChild::Done { result }),
    ]
}

proptest! {
    /// Arbitrary headers and buffers round-trip; arbitrary bytes never panic the readers.
    #[test]
    fn wire_roundtrip_proptest(
        header in (".{0,64}", prop::collection::vec(any::<u64>(), 0..8), any::<Option<bool>>()),
        bufs in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..256), 0..8),
        core in core_msg(),
        child in child_msg(),
        noise in prop::collection::vec(any::<u8>(), 0..512),
    ) {
        let mut out = Vec::new();
        write_frame(&mut out, &header, &bufs).unwrap();
        let back: ((String, Vec<u64>, Option<bool>), Vec<Vec<u8>>) = read_frame(&mut out.as_slice()).unwrap();
        prop_assert_eq!(back, (header, bufs.clone()));
        prop_assert!(out.len() <= MAX_FRAME_BYTES + 4);

        let mut out = Vec::new();
        write_message(&mut out, core.clone(), &bufs).unwrap();
        let back: (SandboxCore, _) = read_message(&mut out.as_slice()).unwrap();
        prop_assert_eq!(back, (core, bufs.clone()));
        let mut out = Vec::new();
        write_message(&mut out, child.clone(), &bufs).unwrap();
        let back: (SandboxChild, _) = read_message(&mut out.as_slice()).unwrap();
        prop_assert_eq!(back, (child, bufs));

        let _ = read_frame::<serde_json::Value>(&mut noise.as_slice());
        let _ = read_message::<SandboxChild>(&mut noise.as_slice());
        let _ = read_message::<SandboxCore>(&mut noise.as_slice());
        // A valid length prefix in front of the noise reaches the header and buffer checks.
        let mut framed = (noise.len() as u32).to_le_bytes().to_vec();
        framed.extend_from_slice(&noise);
        let _ = read_message::<SandboxChild>(&mut framed.as_slice());
    }
}

/// A spawner whose bind never connects in time: it blocks for `delay`, then hands back a child
/// whose kill sets `killed` (Task 7 carry: the bind is under the job's wall).
struct SlowSpawner {
    delay: Duration,
    killed: Arc<std::sync::atomic::AtomicBool>,
}

impl RuntimeSpawner for SlowSpawner {
    fn spawn(&self, _kind: ChildKind) -> Result<ChildProcess, String> {
        std::thread::sleep(self.delay);
        let (a, b) = std::os::unix::net::UnixStream::pair().map_err(|e| e.to_string())?;
        let file =
            |s: std::os::unix::net::UnixStream| std::fs::File::from(std::os::fd::OwnedFd::from(s));
        let killed = self.killed.clone();
        Ok(ChildProcess::new(file(a), file(b), None, move || {
            killed.store(true, std::sync::atomic::Ordering::SeqCst)
        }))
    }
}

/// Rust ends the job at its wall when the spawn (Android's service bind) does not return, and
/// kills the child the spawn hands back late.
#[tokio::test]
async fn spawn_under_wall() {
    let killed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sb = ProcessSandbox::new(Arc::new(SlowSpawner {
        delay: Duration::from_secs(3),
        killed: killed.clone(),
    }));
    let mut j = job("export const main = () => 1;", "[]");
    j.limits.wall = Duration::from_secs(1);
    let t0 = Instant::now();
    let res = sb.run(j).await;
    let took = t0.elapsed();
    assert_eq!(res, Err(SandboxError::TimedOut(1)));
    assert!(took < Duration::from_secs(2), "{took:?}");
    let t1 = Instant::now();
    while !killed.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(
            t1.elapsed() < Duration::from_secs(10),
            "the late child was never killed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
