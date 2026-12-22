//! Plan 2b Task 5: an extension's `pidroid.test` runs in the zero-capability sandbox, against the
//! real bundled Pi Durable, with the vitest-shaped runner and `pidroid:*` mocks; the shipped
//! example's suite is the reference.

use crate::common;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, AgentError, BootGate};
use pidroid_core::convert::{ChildRunner, ConvertError, Converter, Op};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{
    read_draft, ExtTests, ExtensionStore, Snapshot, TestError, TestReport, TranspileCache,
};
use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::SandboxLimits;
use pidroid_core::runtime_child::{DesktopSpawner, ProcessSandbox};
use serde_json::json;
use test_support::ScriptedServer;

fn converter() -> Arc<ChildRunner> {
    Arc::new(ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert")))
}

/// The sandbox in a `pidroid-runtime` child process, as the agent runs it.
fn process_sandbox() -> Arc<ProcessSandbox> {
    Arc::new(ProcessSandbox::new(Arc::new(
        DesktopSpawner::beside_current_exe(),
    )))
}

/// An `ExtTests` over the process sandbox and a transpile cache under `dir` with the real converter.
fn ext_tests(dir: &Path) -> ExtTests {
    let cache = Arc::new(TranspileCache::new(dir.join("ext-js"), converter()));
    ExtTests::new(
        process_sandbox(),
        cache,
        pidroid_core::jsbuild::test_support::base_code()
            .expect("the base builds")
            .clone(),
    )
}

fn fixture(name: &str) -> Snapshot {
    read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ext")
            .join(name),
    )
    .unwrap()
}

/// An example PiDroid ships under `/resources/examples/extensions`.
fn shipped_example(name: &str) -> Snapshot {
    read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime-js/agent-docs/examples/extensions")
            .join(name),
    )
    .unwrap()
}

const INDEX_TS: &str = r#"import { defineExtension } from "@earendil-works/pi-durable";
export const E = defineExtension({ name: "inline" });
"#;

/// Extension `name` 1.0.0 with `index_ts` as its entry and `test_ts` as its `pidroid.test`.
fn inline(name: &str, index_ts: &str, test_ts: &str) -> Snapshot {
    let pkg = json!({
        "name": name,
        "version": "1.0.0",
        "pidroid": {"extensions": ["./index.ts"], "test": "./test.ts"},
    });
    Snapshot {
        files: [
            (
                "package.json".to_string(),
                serde_json::to_vec(&pkg).unwrap(),
            ),
            ("index.ts".to_string(), index_ts.as_bytes().to_vec()),
            ("test.ts".to_string(), test_ts.as_bytes().to_vec()),
        ]
        .into_iter()
        .collect(),
    }
}

async fn run(tests: &ExtTests, snap: &Snapshot) -> Result<TestReport, TestError> {
    tokio::time::timeout(Duration::from_secs(60), tests.run(snap))
        .await
        .expect("the run returns")
}

/// The `Failed` text of a run, which must fail that way.
fn failed(res: Result<TestReport, TestError>) -> String {
    match res {
        Err(TestError::Failed(e)) => e,
        other => panic!("expected Failed, got {other:?}"),
    }
}

/// The shipped `fetch-page` example (plan 2c Task 11, journey J26) passes its one test: in the
/// sandbox `fetch` rejects, and the tool reports that as an error result.
#[tokio::test]
async fn fetch_page_example_suite_passes() {
    let dir = tempfile::tempdir().unwrap();
    let report = run(&ext_tests(dir.path()), &shipped_example("fetch-page"))
        .await
        .unwrap();
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.passed, ["fetch_page > reports a fetch that fails"]);
}

/// The shipped `skill-pack` example (plan 2d Task 7, journey J31) passes its test, and its one
/// skill is found the Pi package way (`skills/`).
#[tokio::test]
async fn skill_pack_example_suite_passes() {
    let dir = tempfile::tempdir().unwrap();
    let snap = shipped_example("skill-pack");
    let skills = pidroid_core::ext::extension_skills(&snap, &snap.manifest().unwrap()).unwrap();
    assert_eq!(skills.roots(), ["skills/trip-notes"]);
    assert_eq!(skills.skills[0].name, "trip-notes");
    assert!(skills.diagnostics.is_empty(), "{:?}", skills.diagnostics);
    let report = run(&ext_tests(dir.path()), &snap).await.unwrap();
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.passed, ["skill-pack > installs under its name"]);
}

/// The shipped `plan-notes` example passes its tests: the sandbox's `pidroid:ui` mock lets the test read the command
/// and tap handlers the extension registers and call them.
#[tokio::test]
async fn plan_notes_example_suite_passes() {
    let dir = tempfile::tempdir().unwrap();
    let report = run(&ext_tests(dir.path()), &shipped_example("plan-notes"))
        .await
        .unwrap();
    assert!(report.ok(), "{report:?}");
    assert_eq!(
        report.passed,
        [
            "plan-notes > installs under its name, with no tools",
            "plan-notes > registers /plan and a tap handler",
            "plan-notes > asks for steps until one is empty, then shows the plan and the count",
            "plan-notes > shows nothing when the first dialog is cancelled",
            "plan-notes > runs side effects only on the pass that has every answer",
            "plan-notes > ticks a step off on a tap, changing only the step's data and the count",
            "plan-notes > ticks a done step off again",
            "plan-notes > binds each step button to the plan's data, carrying only its index",
            "plan-notes > ignores a tap it does not understand",
        ]
    );
}

#[tokio::test]
async fn reference_suite_passes_within_ten_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let report = run(
        &ext_tests(dir.path()),
        &shipped_example("ask-before-sharing"),
    )
    .await
    .unwrap();
    println!(
        "ask-before-sharing suite: {} ms ({})",
        report.ms,
        report.card_text()
    );
    assert!(report.ok(), "{report:?}");
    assert_eq!(
        report.passed,
        [
            "share_file > shares the path the model names",
            "share_file > refuses a relative path"
        ]
    );
    assert!(report.ms < 10_000, "{} ms", report.ms);
    assert!(
        report.card_text().starts_with("passed: 2 tests in "),
        "{}",
        report.card_text()
    );
}

/// A report of `n` passing cases.
fn passing(n: usize, ms: u64) -> TestReport {
    TestReport {
        passed: (0..n).map(|i| format!("case {i}")).collect(),
        failed: vec![],
        passed_count: n,
        failed_count: 0,
        ms,
    }
}

#[test]
fn card_text() {
    let one = passing(1, 1_234);
    assert!(one.ok());
    assert_eq!(one.card_text(), "passed: 1 test in 1.2 s");
    assert_eq!(passing(3, 40).card_text(), "passed: 3 tests in 0.0 s");
    let failing = TestReport {
        failed: vec![("b".into(), "no".into())],
        failed_count: 1,
        ..passing(1, 1_000)
    };
    assert!(!failing.ok());
    assert!(!passing(0, 0).ok());
}

#[tokio::test]
async fn reports_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let tests = ext_tests(dir.path());
    // 60 failing cases with long names: 50 kept, all counted, each name cut.
    let many_failing = inline(
        "many-failing",
        INDEX_TS,
        r#"import { it } from "vitest";
for (let i = 0; i < 60; i++) it(`case ${i} `.padEnd(10_000, "x"), () => { throw new Error("no ".repeat(10_000)); });
"#,
    );
    let report = run(&tests, &many_failing).await.unwrap();
    assert_eq!((report.passed_count, report.failed_count), (0, 60));
    assert_eq!(report.failed.len(), 50);
    assert!(report
        .failed
        .iter()
        .all(|(n, e)| n.chars().count() <= 300 && e.chars().count() <= 300));
    assert!(
        report.failed[49].0.starts_with("case 49 "),
        "{}",
        report.failed[49].0
    );

    // 5,000 cases of 300-character names: over 1 MiB of report.
    let too_many = inline(
        "too-many",
        INDEX_TS,
        r#"import { it } from "vitest";
for (let i = 0; i < 5_000; i++) it(`case ${i} `.padEnd(300, "x"), () => {});
"#,
    );
    assert_eq!(
        failed(run(&tests, &too_many).await),
        "its tests reported too much output"
    );
}

#[tokio::test]
async fn failing_case_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let report = run(&ext_tests(dir.path()), &fixture("greeter-badtest"))
        .await
        .unwrap();
    assert!(!report.ok());
    assert!(report.passed.is_empty(), "{report:?}");
    assert_eq!(report.failed.len(), 1, "{report:?}");
    assert_eq!(report.failed[0].0, "greet > says hello");
    assert!(
        report.failed[0]
            .1
            .contains(r#"expected "Hello, Ada!" to be "Hi""#),
        "{}",
        report.failed[0].1
    );
}

#[tokio::test]
async fn load_errors_and_empty_suites_fail() {
    let dir = tempfile::tempdir().unwrap();
    let tests = ext_tests(dir.path());

    let throws = inline("throws", INDEX_TS, "throw new Error(\"boom at load\");\n");
    let e = failed(run(&tests, &throws).await);
    assert!(e.starts_with("its tests failed to load: "), "{e}");
    assert!(e.contains("boom at load"), "{e}");

    let left_pad = inline("left-pad-user", INDEX_TS, "import \"left-pad\";\n");
    let e = failed(run(&tests, &left_pad).await);
    assert!(e.starts_with("its tests failed to load: "), "{e}");
    assert!(e.contains("unknown import left-pad"), "{e}");

    let empty = inline("empty", INDEX_TS, "");
    assert_eq!(
        failed(run(&tests, &empty).await),
        "its test file registered no tests"
    );

    let mut readme = inline("readme", INDEX_TS, "");
    let pkg = json!({
        "name": "readme",
        "version": "1.0.0",
        "pidroid": {"extensions": ["./index.ts"], "test": "./README.md"},
    });
    readme
        .files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    readme
        .files
        .insert("README.md".into(), b"# Tests\n".to_vec());
    let e = failed(run(&tests, &readme).await);
    assert!(e.starts_with("its tests failed to load: "), "{e}");
    assert!(e.contains("README.md"), "{e}");
}

#[tokio::test]
async fn hanging_tests_fail_within_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let limits = SandboxLimits {
        wall: Duration::from_secs(3),
        ..SandboxLimits::default()
    };
    let tests = ext_tests(dir.path()).with_limits(limits);
    // Transpiled outside the timed runs.
    let _ = run(&tests, &inline("warm", INDEX_TS, "")).await;

    let at_load = inline("hangs", INDEX_TS, "await new Promise(() => {});\n");
    let t0 = Instant::now();
    assert_eq!(
        failed(run(&tests, &at_load).await),
        "its tests did not finish within 3 s"
    );
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());

    let one_case = inline(
        "hangs-once",
        INDEX_TS,
        r#"import { it } from "vitest";
it("never settles", () => new Promise(() => {}), 500);
it("settles", () => {});
"#,
    );
    let report = run(&tests, &one_case).await.unwrap();
    assert_eq!(report.passed, ["settles"]);
    assert_eq!(
        report.failed,
        [(
            "never settles".to_string(),
            "timed out after 500 ms".to_string()
        )]
    );
}

/// A converter that waits `delay` before each transpile, then runs in the desktop child.
struct Slow(Duration);

impl Converter for Slow {
    fn run(
        &self,
        op: Op,
        input: &[u8],
        limit: usize,
        t: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        if matches!(op, Op::Transpile { .. }) {
            std::thread::sleep(self.0);
        }
        ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert")).run(op, input, limit, t)
    }
}

/// The transpile counts toward the run's wall cap (fix wave M1), so a slow one does not hold
/// the one permit for longer than the cap, and the sandbox gets what is left. A transpile
/// past the cap is the converter's slowness, not the tests' fault
/// ([`TestError::ConverterFailed`]); a sandbox job past it is still `Failed`.
#[tokio::test]
async fn slow_transpile_is_converter_failed() {
    let slow = |dir: &Path, delay_ms: u64, wall_s: u64| {
        let cache = Arc::new(TranspileCache::new(
            dir.join("ext-js"),
            Arc::new(Slow(Duration::from_millis(delay_ms))),
        ));
        ExtTests::new(
            process_sandbox(),
            cache,
            pidroid_core::jsbuild::test_support::base_code()
                .expect("the base builds")
                .clone(),
        )
        .with_limits(SandboxLimits {
            wall: Duration::from_secs(wall_s),
            ..SandboxLimits::default()
        })
    };
    // Two files at 1.5 s each, then a test that never settles: 4 s in all, not 3 + 4.
    let dir = tempfile::tempdir().unwrap();
    let hangs = inline("hangs", INDEX_TS, "await new Promise(() => {});\n");
    // Two things are memoized per process and cost seconds the first time: the base's build, and
    // the derived registry (its first read compiles and evaluates the base's `describeDerived()`;
    // the manifest check reads it inside the preparing step, which the wall clock covers). Pay
    // both before the clock starts.
    pidroid_core::jsbuild::test_support::base_code().expect("the base builds");
    pidroid_core::jsbuild::derived::current();
    let t0 = Instant::now();
    assert_eq!(
        failed(run(&slow(dir.path(), 1_500, 4), &hangs).await),
        "its tests did not finish within 4 s"
    );
    assert!(
        t0.elapsed() < Duration::from_millis(5_500),
        "{:?}",
        t0.elapsed()
    );
    // A transpile longer than the whole cap.
    let dir = tempfile::tempdir().unwrap();
    let t0 = Instant::now();
    match run(&slow(dir.path(), 3_000, 1), &hangs).await {
        Err(TestError::ConverterFailed(e)) => assert_eq!(
            e,
            "its tests failed to load: preparing its files took longer than 1 s"
        ),
        other => panic!("expected ConverterFailed, got {other:?}"),
    }
    assert!(
        t0.elapsed() < Duration::from_millis(2_500),
        "{:?}",
        t0.elapsed()
    );
}

#[tokio::test]
async fn spinning_and_heap_bomb_tests_fail() {
    let dir = tempfile::tempdir().unwrap();
    let tests = ext_tests(dir.path());
    let spin = inline(
        "spins",
        INDEX_TS,
        "import { it } from \"vitest\";\nit(\"spins\", () => { for (;;) {} });\n",
    );
    assert_eq!(
        failed(run(&tests, &spin).await),
        "its tests used too much time or memory"
    );
    let bomb = inline(
        "bomb",
        INDEX_TS,
        r#"import { it } from "vitest";
it("allocates", () => {
  const all: number[][] = [];
  for (;;) all.push(new Array(1 << 16).fill(1));
});
"#,
    );
    assert_eq!(
        failed(run(&tests, &bomb).await),
        "its tests used too much time or memory"
    );
}

#[tokio::test]
async fn tests_hold_no_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let probe = inline(
        "probe",
        INDEX_TS,
        r#"import { share } from "pidroid:device";
import { describe, expect, it } from "vitest";

describe("reach", () => {
  it("has no fetch", async () => {
    await expect(fetch("https://example.com")).rejects.toThrow("fetch is unavailable");
  });
  it("cannot import the bundle or another instance", async () => {
    await expect(import("agent")).rejects.toThrow("unknown import agent");
    await expect(import("pidroid:device@other")).rejects.toThrow("unknown import pidroid:device@other");
  });
  it("has no host table", () => {
    expect(typeof (globalThis as Record<string, unknown>).__host).toBe("undefined");
  });
  it("gets the mock, not the device", async () => {
    expect(await share({ path: "/files/a.txt" })).toEqual({ shown: "activity" });
    expect(share).toHaveBeenCalledTimes(1);
  });
});
"#,
    );
    let report = run(&ext_tests(dir.path()), &probe).await.unwrap();
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.passed.len(), 4, "{report:?}");
}

#[tokio::test]
async fn extension_and_test_share_mocks() {
    let dir = tempfile::tempdir().unwrap();
    let snap = inline(
        "nudge",
        r#"import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";
import { notify } from "pidroid:device";

export const notifyUser = defineTool({
  name: "notify_user",
  description: "Post a notification to the user.",
  parameters: obj({ text: str() }),
  execute: async (args, _api, context) => {
    await notify({ title: "Reminder", text: args.text }, context);
    return { output: [{ type: "text", text: "notified" }] };
  },
});
export const Nudge = defineExtension({ name: "nudge", tools: [notifyUser] });
"#,
        r#"import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { notify } from "pidroid:device";
import { expect, it, type Mock } from "vitest";
import { notifyUser } from "./index.ts";

it("notifies through the shared mock", async () => {
  await notifyUser.execute({ text: "hi" }, {} as never, BACKGROUND_CONTEXT);
  expect((notify as unknown as Mock).mock.calls.length).toBe(1);
});
"#,
    );
    let report = run(&ext_tests(dir.path()), &snap).await.unwrap();
    assert_eq!(
        report.passed,
        ["notifies through the shared mock"],
        "{report:?}"
    );
    assert!(report.ok());
}

/// Installs and activates each of `snaps` in the data directory `dir` (no agent running).
fn install(dir: &Path, snaps: &[Snapshot]) {
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    let store = ExtensionStore::new(data, policy).unwrap();
    for snap in snaps {
        let id = store
            .stage(snap, "{}", &pidroid_core::ext::api_stamp())
            .unwrap();
        let v = store.install(&id).unwrap();
        store.set_active(&v.name, Some(&v.version)).unwrap();
    }
}

async fn start(cfg: AgentConfig) -> Agent {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
    .expect("the agent starts")
}

#[tokio::test]
async fn test_specs_are_sandbox_only() {
    let dir = tempfile::tempdir().unwrap();
    let vitest_user = inline(
        "vitest-user",
        r#"import { it } from "vitest";
import { defineExtension } from "@earendil-works/pi-durable";
export const X = it;
export const E = defineExtension({ name: "vitest-user" });
"#,
        "",
    );
    install(dir.path(), &[vitest_user]);
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.converter = converter();
    let agent = start(cfg).await;
    let v = agent
        .extensions()
        .versions()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "vitest-user")
        .unwrap();
    assert!(!v.active);
    let err = v.load_error.unwrap();
    assert!(
        err.starts_with("it failed to load: unknown import vitest (available: "),
        "{err}"
    );
    agent.close().await.unwrap();
}

#[tokio::test]
async fn agent_runs_tests_with_its_hold() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.converter = converter();
    let gate = BootGate::default();
    cfg.debug_ext_tests_hold = Some(gate.clone());
    let agent = start(cfg).await;
    let tests = agent.extension_tests().clone();
    let snap = fixture("greeter-badtest");
    let held = tokio::spawn(async move { tests.run(&snap).await });
    gate.reached.notified().await;
    assert!(!held.is_finished());
    gate.release.notify_one();
    let report = held.await.unwrap().unwrap();
    assert_eq!(report.failed.len(), 1, "{report:?}");
    assert_eq!(agent.extension_tests().debug_runs(), 1);
    agent.close().await.unwrap();
}

#[tokio::test]
async fn one_run_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let tests = Arc::new(ext_tests(dir.path()));
    let gate = BootGate::default();
    tests.debug_hold(Some(gate.clone()));
    let events = Arc::new(Mutex::new(Vec::<(&str, Instant)>::new()));
    let snap = fixture("greeter-badtest");
    let runs: Vec<_> = (0..2)
        .map(|_| {
            let (tests, snap, events) = (tests.clone(), snap.clone(), events.clone());
            tokio::spawn(async move {
                let res = tests.run(&snap).await;
                events.lock().unwrap().push(("end", Instant::now()));
                res
            })
        })
        .collect();
    for _ in 0..2 {
        gate.reached.notified().await;
        events.lock().unwrap().push(("start", Instant::now()));
        // The other run waits for the permit, not at the gate.
        assert!(
            tokio::time::timeout(Duration::from_millis(300), gate.reached.notified())
                .await
                .is_err()
        );
        gate.release.notify_one();
    }
    for r in runs {
        assert!(!r.await.unwrap().unwrap().ok());
    }
    let events = events.lock().unwrap().clone();
    let kinds: Vec<_> = events.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, ["start", "end", "start", "end"]);
    assert!(events.windows(2).all(|w| w[0].1 <= w[1].1));
    assert_eq!(tests.debug_runs(), 2);
}
