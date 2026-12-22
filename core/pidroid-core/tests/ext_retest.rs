//! Plan 2b Task 7 (spec §7.7): installed extensions are re-tested when the bundled packages
//! change. A version whose `tests_stamp` is not the current `api_stamp()` is not loaded at
//! start; a background pass re-runs its tests in the sandbox without holding up `resume()`,
//! loads it hot when they pass (recording the new stamp) and turns it off with a notice when
//! they fail. Turning on an old version re-tests it first. A row is made stale with
//! `set_tests_stamp(name, version, "old")`, which stands for "PiDroid was updated".

use crate::common;

use common::{script, within};

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, AgentError, BootGate, SubmitOutcome};
use pidroid_core::convert::{ChildRunner, ConvertError, Converter, Op};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{api_stamp, read_draft, ExtensionStore, ExtensionVersion, Snapshot};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const RETEST_FAILED: &str = "its tests failed after PiDroid was updated";

fn fixture(name: &str) -> Snapshot {
    read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ext")
            .join(name),
    )
    .unwrap()
}

/// The greeter at `version`; with `passing` false its test expects the wrong greeting.
fn greeter_at(version: &str, passing: bool) -> Snapshot {
    let mut snap = fixture("greeter");
    let pkg = String::from_utf8(snap.files["package.json"].clone()).unwrap();
    snap.files.insert(
        "package.json".into(),
        pkg.replace(
            r#""version": "1.0.0""#,
            &format!(r#""version": "{version}""#),
        )
        .into_bytes(),
    );
    if !passing {
        let test = String::from_utf8(snap.files["test.ts"].clone()).unwrap();
        snap.files.insert(
            "test.ts".into(),
            test.replace(r#"toBe("Hello, Ada!")"#, r#"toBe("Hi")"#)
                .into_bytes(),
        );
    }
    snap
}

/// Installs each of `snaps` in the data directory `dir` (no agent running) as the trusted
/// install flow does, the last version of each name active; those with `stale` set get the
/// tests stamp `old`.
fn install(dir: &Path, snaps: &[(Snapshot, bool)]) {
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    let store = ExtensionStore::new(data, policy).unwrap();
    for (snap, stale) in snaps {
        let id = store.stage(snap, "{}", &api_stamp()).unwrap();
        let v = store.install(&id).unwrap();
        store.set_active(&v.name, Some(&v.version)).unwrap();
        if *stale {
            store.set_tests_stamp(&v.name, &v.version, "old").unwrap();
        }
    }
}

/// The installed versions, read with no agent running.
fn stored_versions(dir: &Path) -> Vec<ExtensionVersion> {
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    ExtensionStore::new(data, policy)
        .unwrap()
        .versions()
        .unwrap()
}

/// One Anthropic SSE answer that calls `greet` for Ada.
fn greet_sse() -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    let input = json!({"name": "Ada", "path": "/workspace/hello.txt"});
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"greet","input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ),
        ev("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

/// The model server: `turns` turns, each calling `greet` and then answering.
async fn model(turns: usize) -> ScriptedServer {
    let scripts = (0..turns)
        .flat_map(|_| [script(&greet_sse()), script(HELLO)])
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn start(cfg: AgentConfig) -> Agent {
    within("start", async {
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
}

/// Submits a turn whose model calls `greet`; the tool's result.
async fn greet(agent: &Agent, id: &str) -> String {
    let outcome = within("submit", agent.submit("greet Ada", id, None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let out = agent
        .debug_call("agent", "debugToolResults", "[]")
        .await
        .unwrap();
    let results: Vec<String> = serde_json::from_str(&out).unwrap();
    results.last().cloned().unwrap_or_default()
}

async fn loaded(agent: &Agent, name: &str) -> bool {
    agent.debug_extensions().await.unwrap().contains_key(name)
}

fn version(agent: &Agent, name: &str, version: &str) -> ExtensionVersion {
    agent
        .extensions()
        .versions()
        .unwrap()
        .into_iter()
        .find(|v| v.name == name && v.version == version)
        .unwrap_or_else(|| panic!("{name} {version} is not installed"))
}

/// The `ExtensionFailed` notices: `(name, reason)`.
fn failed_notices(agent: &Agent) -> Vec<(String, String)> {
    agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::ExtensionFailed)
        .map(|n| {
            (
                n.detail["name"].as_str().unwrap_or_default().to_string(),
                n.detail["reason"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// An empty stamp (no build loaded yet) is never recorded as a passed-tests stamp.
#[test]
fn an_empty_stamp_is_never_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    let store = ExtensionStore::new(data, policy).unwrap();
    let snap = fixture("greeter");
    let err = store.stage(&snap, "{}", "").unwrap_err().to_string();
    assert!(err.contains("not loaded yet"), "{err}");
    let id = store.stage(&snap, "{}", "stamp").unwrap();
    let v = store.install(&id).unwrap();
    let err = store
        .set_tests_stamp(&v.name, &v.version, "")
        .unwrap_err()
        .to_string();
    assert!(err.contains("not loaded yet"), "{err}");
}

#[tokio::test]
async fn stale_version_is_retested_then_loaded() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), true)]);
    let model = model(1).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    within("re-tests", agent.debug_retests_done()).await;
    assert!(loaded(&agent, "greeter").await);
    let v = version(&agent, "greeter", "1.0.0");
    assert!(v.active);
    assert_eq!(v.tests_stamp.as_deref(), Some(api_stamp().as_str()));
    assert_eq!(v.load_error, None);
    assert_eq!(agent.extension_tests().debug_runs(), 1);
    assert_eq!(greet(&agent, "r1").await, "Hello, Ada!");
    assert!(agent.notices().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 3: a held re-test does not hold up `resume()`; a call of the waiting
/// extension's tool meanwhile gets the Harness's `unavailable` result, and works after.
#[tokio::test]
async fn resume_is_not_blocked_by_retests() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), true)]);
    let model = model(2).await;
    let gate = BootGate::default();
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.debug_ext_tests_hold = Some(gate.clone());
    let agent = start(cfg).await;
    within("the held run", gate.reached.notified()).await;
    tokio::time::timeout(Duration::from_secs(10), agent.resume())
        .await
        .expect("resume waited for the re-test")
        .unwrap();
    assert!(!loaded(&agent, "greeter").await);
    let unavailable = greet(&agent, "r1").await;
    assert!(
        unavailable.contains("Tool greet is not available"),
        "{unavailable}"
    );
    gate.release.notify_one();
    within("re-tests", agent.debug_retests_done()).await;
    assert_eq!(greet(&agent, "r2").await, "Hello, Ada!");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn failing_retest_turns_off_with_notice() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[
            (fixture("greeter-badtest"), true),
            (fixture("greeter"), false),
        ],
    );
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    within("re-tests", agent.debug_retests_done()).await;
    let v = version(&agent, "greeter-badtest", "1.0.0");
    assert!(!v.active);
    let err = v.load_error.unwrap_or_default();
    assert!(
        err.starts_with(&format!(
            "{RETEST_FAILED}: greet > says hello: expected \"Hello, Ada!\" to be \"Hi\""
        )),
        "{err}"
    );
    assert_eq!(v.tests_stamp.as_deref(), Some("old"));
    // The Inbox shows `greeter-badtest 1.0.0: <reason>` (`ui/inbox.rs` `notice_text`).
    assert_eq!(
        failed_notices(&agent),
        vec![("greeter-badtest".to_string(), err)]
    );
    assert!(!loaded(&agent, "greeter-badtest").await);
    assert!(loaded(&agent, "greeter").await);
    within("close", agent.close()).await.unwrap();
}

/// A converter whose transpiles fail with `error` the first `fails` times (all of them with
/// `usize::MAX`), then run in the desktop child.
struct Flaky {
    error: ConvertError,
    fails: AtomicUsize,
    inner: ChildRunner,
}

impl Flaky {
    fn new(error: ConvertError, fails: usize) -> Arc<Self> {
        Arc::new(Self {
            error,
            fails: AtomicUsize::new(fails),
            inner: ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert")),
        })
    }
}

impl Converter for Flaky {
    fn run(
        &self,
        op: Op,
        input: &[u8],
        limit: usize,
        t: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        if matches!(op, Op::Transpile { .. })
            && self
                .fails
                .fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1))
                .is_ok()
        {
            return Err(self.error.clone());
        }
        self.inner.run(op, input, limit, t)
    }
}

/// The load error of a version whose re-test could not run (fix wave M2).
const COULD_NOT_RUN: &str = "its tests could not run yet; turn it off and on to retry";

/// A re-test that could not run (the converter stays busy, or crashes on a file twice in a
/// row: fix wave M4) is not the version's fault: it stays active and stale, unloaded, with no
/// notice; its load error says why (fix wave M2), and the next start re-tests it and clears it.
#[tokio::test]
async fn unavailable_retest_stays_stale() {
    for error in [ConvertError::Busy, ConvertError::Crashed("gone".into())] {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), &[(fixture("greeter"), true)]);
        let model = ScriptedServer::start(vec![]).await;
        let mut cfg = test_config(dir.path(), &model.origin());
        cfg.converter = Flaky::new(error.clone(), usize::MAX);
        let agent = start(cfg).await;
        within("re-tests", agent.debug_retests_done()).await;
        let v = version(&agent, "greeter", "1.0.0");
        assert!(v.active, "{error}");
        assert_eq!(v.tests_stamp.as_deref(), Some("old"), "{error}");
        let err = v.load_error.unwrap_or_default();
        assert!(err.starts_with(COULD_NOT_RUN), "{error}: {err}");
        assert!(!loaded(&agent, "greeter").await, "{error}");
        assert!(agent.notices().unwrap().is_empty(), "{error}");
        within("close", agent.close()).await.unwrap();

        let agent = start(test_config(dir.path(), &model.origin())).await;
        within("re-tests", agent.debug_retests_done()).await;
        assert!(loaded(&agent, "greeter").await, "{error}");
        let v = version(&agent, "greeter", "1.0.0");
        assert_eq!(
            v.tests_stamp.as_deref(),
            Some(api_stamp().as_str()),
            "{error}"
        );
        assert_eq!(v.load_error, None, "{error}");
        within("close", agent.close()).await.unwrap();
    }
}

/// A re-test whose transpile hits the wall cap is the converter's slowness: the version stays
/// active and stale, with the "could not run yet" load error and no notice.
#[tokio::test]
async fn slow_transpile_retest_stays_active() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), true)]);
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.converter = Arc::new(Slow(Duration::from_secs(2)));
    cfg.debug_ext_tests_wall = Some(Duration::from_secs(1));
    let agent = start(cfg).await;
    within("re-tests", agent.debug_retests_done()).await;
    let v = version(&agent, "greeter", "1.0.0");
    assert!(v.active);
    assert_eq!(v.tests_stamp.as_deref(), Some("old"));
    let err = v.load_error.unwrap_or_default();
    assert!(err.starts_with(COULD_NOT_RUN), "{err}");
    assert!(!loaded(&agent, "greeter").await);
    assert!(agent.notices().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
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

/// Turning a version on again after its re-test could not run re-tests it; once they pass,
/// its load error is cleared (fix wave M2).
#[tokio::test]
async fn turning_on_after_unavailable_retest_clears_the_error() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), true)]);
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    // Busy for the whole pass (a retried transpile asks twice), then working.
    cfg.converter = Flaky::new(ConvertError::Busy, 2);
    let agent = start(cfg).await;
    within("re-tests", agent.debug_retests_done()).await;
    let err = version(&agent, "greeter", "1.0.0")
        .load_error
        .unwrap_or_default();
    assert!(err.starts_with(COULD_NOT_RUN), "{err}");
    within("turn off", agent.deactivate("greeter"))
        .await
        .unwrap();
    within("turn on", agent.activate("greeter", "1.0.0"))
        .await
        .unwrap();
    let v = version(&agent, "greeter", "1.0.0");
    assert!(v.active);
    assert_eq!(v.load_error, None);
    assert_eq!(v.tests_stamp.as_deref(), Some(api_stamp().as_str()));
    assert!(loaded(&agent, "greeter").await);
    assert!(agent.notices().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 5: closed during its re-test, a version keeps its old stamp (it is never
/// loaded untested), and the next start re-tests it.
#[tokio::test]
async fn interrupted_retest_runs_again() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), true)]);
    let model = ScriptedServer::start(vec![]).await;
    let gate = BootGate::default();
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.debug_ext_tests_hold = Some(gate.clone());
    let agent = start(cfg).await;
    within("the held run", gate.reached.notified()).await;
    within("close", agent.close()).await.unwrap();
    // `close` aborted the pass, so the data directory is free at once (Q15).
    let v = stored_versions(dir.path())
        .into_iter()
        .find(|v| v.name == "greeter")
        .unwrap();
    assert_eq!(v.tests_stamp.as_deref(), Some("old"));
    assert!(v.active);

    let agent = start(test_config(dir.path(), &model.origin())).await;
    within("re-tests", agent.debug_retests_done()).await;
    assert_eq!(agent.extension_tests().debug_runs(), 1);
    assert!(loaded(&agent, "greeter").await);
    within("close", agent.close()).await.unwrap();
}

/// Turning on an older, stale version (a rollback) re-tests it first: a failing one is
/// refused and the active version stays; a passing one activates with the new stamp.
#[tokio::test]
async fn rollback_retests_an_old_version() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[
            (greeter_at("1.0.0", false), true),
            (greeter_at("1.0.1", true), true),
            (greeter_at("1.0.2", true), false),
        ],
    );
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    within("re-tests", agent.debug_retests_done()).await;
    assert_eq!(agent.extension_tests().debug_runs(), 0);

    let err = within("rollback", agent.activate("greeter", "1.0.0"))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("greeter 1.0.0: its tests failed: "), "{err}");
    let old = version(&agent, "greeter", "1.0.0");
    assert!(!old.active);
    assert!(
        old.load_error
            .unwrap_or_default()
            .starts_with("its tests failed: "),
        "no load error"
    );
    assert_eq!(old.tests_stamp.as_deref(), Some("old"));
    assert!(version(&agent, "greeter", "1.0.2").active);

    within("rollback", agent.activate("greeter", "1.0.1"))
        .await
        .unwrap();
    let v = version(&agent, "greeter", "1.0.1");
    assert!(v.active);
    assert_eq!(v.tests_stamp.as_deref(), Some(api_stamp().as_str()));
    assert!(!version(&agent, "greeter", "1.0.2").active);
    assert_eq!(agent.extension_tests().debug_runs(), 2);
    within("close", agent.close()).await.unwrap();
}

/// A version whose stamp is current loads during `start`, with no sandbox run.
#[tokio::test]
async fn fresh_versions_load_at_boot() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), false)]);
    let model = ScriptedServer::start(vec![]).await;
    let gate = BootGate::default();
    let mut cfg = test_config(dir.path(), &model.origin());
    // Any sandbox run would wait here forever.
    cfg.debug_ext_tests_hold = Some(gate);
    let agent = start(cfg).await;
    assert!(loaded(&agent, "greeter").await);
    within("re-tests", agent.debug_retests_done()).await;
    assert_eq!(agent.extension_tests().debug_runs(), 0);
    within("close", agent.close()).await.unwrap();
}

/// Turning an extension off does not wait for its re-test, and a run that finishes after it
/// changes nothing: the extension stays off and unloaded, with no notice.
#[tokio::test]
async fn deactivate_during_retest_wins() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), true)]);
    let model = ScriptedServer::start(vec![]).await;
    let gate = BootGate::default();
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.debug_ext_tests_hold = Some(gate.clone());
    let agent = Arc::new(start(cfg).await);
    within("the held run", gate.reached.notified()).await;
    let off = tokio::spawn({
        let agent = agent.clone();
        async move { agent.deactivate("greeter").await }
    });
    tokio::time::timeout(Duration::from_secs(10), off)
        .await
        .expect("deactivate waited for the re-test")
        .unwrap()
        .unwrap();
    gate.release.notify_one();
    within("re-tests", agent.debug_retests_done()).await;
    assert_eq!(agent.extension_tests().debug_runs(), 1);
    assert!(!loaded(&agent, "greeter").await);
    let v = version(&agent, "greeter", "1.0.0");
    assert!(!v.active);
    assert_eq!(v.tests_stamp.as_deref(), Some("old"));
    assert!(agent.notices().unwrap().is_empty());
    let agent = Arc::try_unwrap(agent).ok().unwrap();
    within("close", agent.close()).await.unwrap();
}

/// A version waiting for its re-test at start keeps its slot surfaces: only an extension that is
/// off or gone loses them at boot. They are still there once the re-test has loaded it.
#[tokio::test]
async fn stale_version_keeps_its_slots_until_retested() {
    use pidroid_core::ui_slots::{SlotName, SlotSurfaceIn};
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[(fixture("greeter"), false)]);
    let model = model(0).await;
    let segment = SlotSurfaceIn {
        catalog_id: pidroid_core::surfaces::BASIC_CATALOG_V1.into(),
        components: json!([{"id": "root", "component": "Text", "text": "greeter's"}]),
        data: json!({}),
    };
    let agent = start(test_config(dir.path(), &model.origin())).await;
    agent
        .debug_surfaces()
        .slot_set(
            SlotName::Status,
            "greeter",
            "seg",
            None,
            Some(segment),
            0,
            1,
        )
        .unwrap();
    within("close", agent.close()).await.unwrap();
    {
        let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
        ExtensionStore::new(data, policy)
            .unwrap()
            .set_tests_stamp("greeter", "1.0.0", "old")
            .unwrap();
    }
    let greeter_slots = |agent: &Agent| {
        agent
            .debug_surfaces()
            .slots_for("1", &[])
            .unwrap()
            .into_iter()
            .filter(|e| e.ext == "greeter")
            .map(|e| e.key)
            .collect::<Vec<_>>()
    };
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert_eq!(greeter_slots(&agent), ["seg"]);
    within("re-tests", agent.debug_retests_done()).await;
    assert!(loaded(&agent, "greeter").await);
    assert_eq!(greeter_slots(&agent), ["seg"]);
    within("close", agent.close()).await.unwrap();
}
