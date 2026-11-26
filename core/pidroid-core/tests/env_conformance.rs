//! Pi Durable's own `ExecutionEnv` conformance suite, run inside the Agent's runtime against
//! `VfsExecutionEnv` over the Rust VFS (Tasks 10 and 11).

mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use common::{end_task, lease, test_config};
use pidroid_core::agent::Agent;
use serde_json::Value;

const BUNDLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime-js/dist/conformance.mjs"
);

/// No request reaches it; these agents never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// Durable's exec cases: `exec` is unsupported in v1, so these are the expected failures
/// (owner answer 1), verbatim from pi-durable 1.6.0.
const EXEC_CASES: [&str; 6] = [
    "argv exec passes arguments to the program without shell parsing",
    "exec reports the stream of every chunk in both forms",
    "argv exec honors cwd and exit codes",
    "argv exec reports missing programs and empty argv as spawn errors",
    "windowed exec keeps the exact tail and counts what it skips",
    "argv exec distinguishes timeout from abort",
];

/// Cases the suite does not generate with `symlinks: false` (ruling R-a).
const SYMLINK_CASES: [&str; 3] = [
    "listFiles lists symbolic links without following them",
    "binary reader follows symlinks unless noFollow refuses the final one",
    "watch reports changes to the file a watched symbolic link points to",
];

async fn agent_with_bundle() -> (tempfile::TempDir, Agent) {
    agent_with_bundle_polling(false).await
}

/// [`agent_with_bundle`], with watches that poll (`debug_watch_polling`) when `polling`.
async fn agent_with_bundle_polling(polling: bool) -> (tempfile::TempDir, Agent) {
    let source = std::fs::read_to_string(BUNDLE).unwrap_or_else(|e| {
        panic!("{BUNDLE}: {e}. Run `npm run build:conformance` in runtime-js first")
    });
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.debug_watch_polling = polling;
    let agent = Agent::start(cfg).await.unwrap();
    agent
        .debug_load_module("conformance", &source)
        .await
        .unwrap();
    (dir, agent)
}

fn names(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap_or_else(|| panic!("expected an array, got {v}"))
        .iter()
        .map(|n| n.as_str().expect("a case name").to_string())
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Native watching (OS events).
#[tokio::test]
async fn durable_env_conformance() {
    env_conformance(false).await;
}

/// The polling fallback.
#[tokio::test]
async fn durable_env_conformance_polling() {
    env_conformance(true).await;
}

async fn env_conformance(polling: bool) {
    let (_dir, agent) = agent_with_bundle_polling(polling).await;
    let out = tokio::time::timeout(
        Duration::from_secs(600),
        agent.debug_call("conformance", "runEnvConformance", r#"[{"watch":true}]"#),
    )
    .await
    .expect("env conformance did not finish within 600 s")
    .unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    let failed = v["failed"].as_array().expect("failed list");
    for f in failed {
        eprintln!("FAILED {}: {}", f["name"], f["error"]);
    }
    let generated = names(&v["generated"]);
    let passed = names(&v["passed"]);
    let expected_failures = names(&v["expectedFailures"]);
    let skipped = names(&v["skipped"]);
    eprintln!(
        "env conformance (polling: {polling}): {} generated, {} passed, {} expected failures, {} skipped, {} failed",
        generated.len(),
        passed.len(),
        expected_failures.len(),
        skipped.len(),
        failed.len()
    );
    assert!(
        failed.is_empty(),
        "{} env conformance case(s) failed",
        failed.len()
    );

    // Exact set equality (owner answer 1): every generated case but exec passes, the watch
    // cases included, and nothing is skipped.
    let exec = set(&EXEC_CASES);
    assert_eq!(
        expected_failures, exec,
        "expected failures are the exec cases"
    );
    let want_passed: BTreeSet<String> = generated.difference(&exec).cloned().collect();
    assert_eq!(passed, want_passed, "every other generated case passes");
    assert!(skipped.is_empty(), "skipped: {skipped:?}");
    assert_eq!(passed.len() + expected_failures.len(), generated.len());
    let watch = passed.iter().filter(|n| n.starts_with("watch ")).count();
    assert_eq!(watch, 8, "Durable's eight watch cases pass");

    for name in SYMLINK_CASES {
        assert!(!generated.contains(name), "{name:?} was generated");
    }
    let list_files = generated
        .iter()
        .filter(|n| n.starts_with("listFiles "))
        .count();
    assert_eq!(list_files, 4, "the four listFiles cases are generated");
}

#[tokio::test]
async fn exec_unavailable() {
    let (_dir, agent) = agent_with_bundle().await;
    let code = agent
        .debug_call("conformance", "probeExecErrorCode", "[]")
        .await
        .unwrap();
    assert_eq!(code, r#""shell_unavailable""#);
}

/// Rust returns at most 32 MiB (`MAX_CALL_BYTES`) per `vfs_reader_read`; the JS reader reads on
/// to the requested length or the end of the file (ruling V4).
#[tokio::test]
async fn binary_reader_reads_past_the_per_call_cap() {
    let (dir, agent) = agent_with_bundle().await;
    let size: u64 = (32 << 20) + 5;
    let file = std::fs::File::create(dir.path().join("vfs/workspace/big.bin")).unwrap();
    file.set_len(size).unwrap();
    let read = |offset: u64, length: u64| {
        let args = format!(r#"["/workspace/big.bin", {offset}, {length}]"#);
        let agent = &agent;
        async move {
            agent
                .debug_call("conformance", "probeReaderRead", &args)
                .await
                .unwrap()
        }
    };
    assert_eq!(read(0, size).await, size.to_string());
    assert_eq!(read(1, size + 100).await, (size - 1).to_string());
}

/// `readBinaryFile` (and `readTextFile` over it) refuses a file over 32 MiB before reading it.
#[tokio::test]
async fn whole_file_reads_are_capped_at_32_mib() {
    let (dir, agent) = agent_with_bundle().await;
    let read = |size: u64| {
        let path = dir.path().join("vfs/workspace/big.bin");
        let agent = &agent;
        async move {
            std::fs::File::create(&path).unwrap().set_len(size).unwrap();
            agent
                .debug_call(
                    "conformance",
                    "probeReadBinaryFile",
                    r#"["/workspace/big.bin"]"#,
                )
                .await
                .unwrap()
        }
    };
    assert_eq!(read((32 << 20) + 1).await, r#""invalid""#);
    assert_eq!(read(32 << 20).await, (32u64 << 20).to_string());
    assert_eq!(read(0).await, "0");
}

/// `probeWriteFile(path, size, call)`: `"ok"` or `"<code>: <message>"`.
async fn probe_write_call(agent: &Agent, path: &str, size: usize, call: Option<&str>) -> String {
    let out = agent
        .debug_call(
            "conformance",
            "probeWriteFile",
            &serde_json::json!([path, size, call]).to_string(),
        )
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

/// `probeWriteFile(path, size)`, naming no tool call.
async fn probe_write(agent: &Agent, path: &str, size: usize) -> String {
    probe_write_call(agent, path, size, None).await
}

/// A write is one host call under one authorization, and a lease covers every host call of its
/// tool call (ruling O9), so an 8 MiB write and a second write both land (Task 13a review,
/// Important 2: chunked writes spent the grant on the first 1 MiB and truncated the file).
#[tokio::test]
async fn lease_covers_a_large_write() {
    let (dir, agent) = agent_with_bundle().await;
    let path = "/files/big.bin";
    lease(
        &agent,
        "t1",
        serde_json::json!({"kind": "fs", "mount": "/files", "op": "write", "path": path}),
    )
    .await;
    let size = 8 << 20;
    assert_eq!(probe_write_call(&agent, path, size, Some("t1")).await, "ok");
    let on_disk = std::fs::read(dir.path().join("vfs/files/big.bin")).unwrap();
    assert_eq!(on_disk.len(), size);
    assert!(on_disk
        .iter()
        .enumerate()
        .all(|(i, b)| *b == (i & 255) as u8));
    assert_eq!(probe_write_call(&agent, path, 1, Some("t1")).await, "ok");
    assert_eq!(
        std::fs::metadata(dir.path().join("vfs/files/big.bin"))
            .unwrap()
            .len(),
        1
    );
    let none = probe_write(&agent, path, 1).await;
    assert!(
        none.starts_with("permission_denied: CapabilityRequired"),
        "{none}"
    );
    end_task(&agent, "t1").await;
    let ended = probe_write_call(&agent, path, 1, Some("t1")).await;
    assert!(
        ended.starts_with("permission_denied: CapabilityRequired"),
        "{ended}"
    );
}

/// One write carries at most `MAX_CALL_BYTES`; more is refused before any host call.
#[tokio::test]
async fn oversize_write_refused() {
    let (dir, agent) = agent_with_bundle().await;
    let got = probe_write(&agent, "/workspace/x", (32 << 20) + 1).await;
    assert!(got.starts_with("invalid: LimitExceeded"), "{got}");
    assert!(!dir.path().join("vfs/workspace/x").exists());
}
