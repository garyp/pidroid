//! Pi Durable's own `ExecutionEnv` conformance suite, run inside the Agent's runtime against
//! `VfsExecutionEnv` over the Rust VFS (Tasks 10 and 11). The runner and its exact-set check
//! are shared with the Android self-tests (`pidroid_core::conformance`).

use crate::common;

use common::{end_task, lease, spec, test_config};
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::GrantScope;
use pidroid_core::conformance::{check_env_result, run_env_conformance, EXEC_CASES, SYMLINK_CASES};
use serde_json::{json, Value};

const BUNDLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime-js/dist/conformance.mjs"
);

/// No request reaches it; these agents never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

fn bundle_source() -> String {
    std::fs::read_to_string(BUNDLE).unwrap_or_else(|e| {
        panic!("{BUNDLE}: {e}. Run `npm run build:conformance` in runtime-js first")
    })
}

/// An agent over a fresh data directory with no module loaded; watches poll
/// (`debug_watch_polling`) when `polling`.
async fn agent_polling(polling: bool) -> (tempfile::TempDir, Agent) {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.debug_watch_polling = polling;
    cfg.limits.cpu_slice = pidroid_core::conformance::CONFORMANCE_CPU_SLICE;
    let agent = Agent::start(cfg).await.unwrap();
    (dir, agent)
}

/// An agent with the conformance bundle loaded as module `conformance`.
async fn agent_with_bundle() -> (tempfile::TempDir, Agent) {
    let (dir, agent) = agent_polling(false).await;
    agent
        .debug_load_module("conformance", &bundle_source())
        .await
        .unwrap();
    (dir, agent)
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
    let (_dir, agent) = agent_polling(polling).await;
    let v = run_env_conformance(&agent, &bundle_source()).await.unwrap();
    for f in v["failed"].as_array().into_iter().flatten() {
        eprintln!("FAILED {}: {}", f["name"], f["error"]);
    }
    match check_env_result(&v) {
        Ok(summary) => eprintln!("env conformance (polling: {polling}): {summary}"),
        Err(e) => panic!("env conformance (polling: {polling}): {e}"),
    }
}

/// A well-formed result: every generated case passes but the exec cases.
fn good_result() -> Value {
    let mut passed: Vec<String> = (0..8).map(|i| format!("watch case {i}")).collect();
    passed.extend((0..4).map(|i| format!("listFiles case {i}")));
    let mut generated: Vec<String> = EXEC_CASES.iter().map(|s| s.to_string()).collect();
    generated.extend(passed.iter().cloned());
    json!({
        "generated": generated,
        "passed": passed,
        "expectedFailures": EXEC_CASES,
        "skipped": [],
        "failed": [],
    })
}

/// `check_env_result` holds the exact sets: a failure, a skip, a missing expected failure, a
/// generated symlink case or a missing pass is an error.
#[test]
fn check_env_result_is_exact() {
    let good = good_result();
    check_env_result(&good).unwrap();
    let mut failed = good.clone();
    failed["failed"] = json!([{"name": "x", "error": "boom"}]);
    assert!(check_env_result(&failed).unwrap_err().contains("boom"));
    let mut skipped = good.clone();
    skipped["skipped"] = json!(["watch case 0"]);
    assert!(check_env_result(&skipped).is_err());
    let mut no_exec = good.clone();
    no_exec["expectedFailures"] = json!(&EXEC_CASES[1..]);
    assert!(check_env_result(&no_exec).is_err());
    let mut symlink = good.clone();
    for key in ["generated", "passed"] {
        symlink[key]
            .as_array_mut()
            .unwrap()
            .push(json!(SYMLINK_CASES[0]));
    }
    assert!(check_env_result(&symlink).unwrap_err().contains("symbolic"));
    let mut missing = good;
    missing["passed"].as_array_mut().unwrap().pop();
    assert!(check_env_result(&missing).unwrap_err().contains("missing"));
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

/// A file larger than the heap is an error that says so, however it is asked for, and the runtime
/// goes on: the same file is then read through a handle.
#[tokio::test]
async fn a_file_that_does_not_fit_in_memory_is_an_error_and_not_a_restart() {
    let (dir, agent) = agent_with_bundle().await;
    let workspace = dir.path().join("vfs/workspace");
    let sized = |name: &str, mib: u64| {
        let file = std::fs::File::create(workspace.join(name)).unwrap();
        file.set_len(mib << 20).unwrap();
    };
    sized("300", 300);
    sized("100", 100);
    sized("40", 40);
    let read = |paths: Vec<&'static str>, text: bool| {
        let agent = &agent;
        async move {
            let args = json!([paths, text]).to_string();
            let out = agent
                .debug_call("conformance", "probeReadFiles", &args)
                .await
                .unwrap();
            serde_json::from_str::<Vec<Value>>(&out).unwrap()
        }
    };
    let too_large = |v: &Value, mb: u64| {
        let v = v.as_str().unwrap_or_else(|| panic!("read {v} bytes"));
        let says = format!("is {mb} MB, more than fits in memory. Read it in parts.");
        assert!(v.contains(&says), "{v}");
    };
    too_large(&read(vec!["/workspace/300"], false).await[0], 315);
    too_large(&read(vec!["/workspace/300"], true).await[0], 315);
    // Its bytes fit; its text beside them does not.
    too_large(&read(vec!["/workspace/100"], true).await[0], 105);
    assert_eq!(
        read(vec!["/workspace/100"], false).await,
        [json!(100 << 20)]
    );
    assert_eq!(read(vec!["/workspace/40"], true).await, [json!(40 << 20)]);
    // Two that fit one at a time do not both count on the same room.
    let both = read(vec!["/workspace/40", "/workspace/40"], true).await;
    assert_eq!(both[0], json!(40 << 20));
    too_large(&both[1], 42);

    let copied = agent
        .debug_call(
            "conformance",
            "probeCopyByHandle",
            r#"["/workspace/300", "/workspace/copy", 8388608]"#,
        )
        .await
        .unwrap();
    assert_eq!(copied, (300u64 << 20).to_string());
    assert_eq!(
        std::fs::metadata(workspace.join("copy")).unwrap().len(),
        300 << 20
    );
}

/// A 40 MiB file, more than one host call carries, is copied whole and in pieces, on disk and to
/// and from a picked folder.
#[tokio::test]
async fn a_40_mib_file_is_read_written_and_copied() {
    let docs = tempfile::tempdir().unwrap();
    let shared = std::sync::Arc::new(pidroid_core::vfs::DirSharedFs::new());
    shared.add_tree("docs", docs.path().to_path_buf());
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.limits.cpu_slice = pidroid_core::conformance::CONFORMANCE_CPU_SLICE;
    cfg.shared = Some(shared);
    let agent = Agent::start(cfg).await.unwrap();
    agent
        .debug_load_module("conformance", &bundle_source())
        .await
        .unwrap();
    for verb in [Verb::Read, Verb::Write] {
        agent
            .grants()
            .set(spec(
                verb,
                path::fs("/shared").unwrap(),
                Mode::Allow,
                GrantScope::Always,
            ))
            .unwrap();
    }
    let workspace = dir.path().join("vfs/workspace");
    // Characters of one, two, three and four bytes, so pieces end within one.
    let pattern = "a\u{e9}\u{20ac}\u{1f600}\n".as_bytes();
    let content: Vec<u8> = pattern
        .iter()
        .copied()
        .cycle()
        .take((40 << 20) / pattern.len() * pattern.len())
        .collect();
    std::fs::write(workspace.join("a"), &content).unwrap();
    let copy = |export: &'static str, args: Value| {
        let agent = &agent;
        async move {
            agent
                .debug_call("conformance", export, &args.to_string())
                .await
                .unwrap()
        }
    };
    let same = |path: std::path::PathBuf| {
        assert!(std::fs::read(&path).unwrap() == content, "{path:?} differs");
    };
    for (from, to) in [
        ("/workspace/a", "/workspace/b"),
        ("/workspace/b", "/shared/docs/c"),
        ("/shared/docs/c", "/workspace/d"),
    ] {
        copy("probeCopyWhole", json!([from, to, false])).await;
        copy(
            "probeCopyByHandle",
            json!([from, format!("{to}2"), 3_000_001]),
        )
        .await;
    }
    copy(
        "probeCopyWhole",
        json!(["/workspace/a", "/workspace/t", true]),
    )
    .await;
    for name in ["b", "b2", "d", "d2", "t"] {
        same(workspace.join(name));
    }
    same(docs.path().join("c"));
    same(docs.path().join("c2"));
}

/// `VfsExecutionEnv.flushDir` reaches `vfs_flush_dir`: ok on a directory, `not_directory` on a file.
#[tokio::test]
async fn flush_dir_on_directory_and_file() {
    let (dir, agent) = agent_with_bundle().await;
    std::fs::create_dir(dir.path().join("vfs/workspace/sub")).unwrap();
    std::fs::write(dir.path().join("vfs/workspace/f.txt"), b"x").unwrap();
    let flush = |path: &'static str| {
        let agent = &agent;
        async move {
            agent
                .debug_call("conformance", "probeFlushDir", &json!([path]).to_string())
                .await
                .unwrap()
        }
    };
    assert_eq!(flush("/workspace/sub").await, r#""ok""#);
    assert_eq!(flush("/workspace").await, r#""ok""#);
    assert_eq!(flush("/workspace/f.txt").await, r#""not_directory""#);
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
    let k = lease(
        &agent,
        "t1",
        serde_json::json!({"verb": "write", "path": format!("/fs{path}")}),
    )
    .await;
    let size = 8 << 20;
    assert_eq!(probe_write_call(&agent, path, size, Some(&k)).await, "ok");
    let on_disk = std::fs::read(dir.path().join("vfs/files/big.bin")).unwrap();
    assert_eq!(on_disk.len(), size);
    assert!(on_disk
        .iter()
        .enumerate()
        .all(|(i, b)| *b == (i & 255) as u8));
    assert_eq!(probe_write_call(&agent, path, 1, Some(&k)).await, "ok");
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
    let ended = probe_write_call(&agent, path, 1, Some(&k)).await;
    assert!(
        ended.starts_with("permission_denied: CapabilityRequired"),
        "{ended}"
    );
}

/// A `writeFile` of more than one host call carries is written in pieces, under one lease as well.
#[tokio::test]
async fn a_lease_covers_a_write_in_pieces() {
    let (dir, agent) = agent_with_bundle().await;
    let path = "/files/x";
    let k = lease(
        &agent,
        "t1",
        json!({"verb": "write", "path": format!("/fs{path}")}),
    )
    .await;
    let size = (32 << 20) + 1;
    assert_eq!(probe_write_call(&agent, path, size, Some(&k)).await, "ok");
    let on_disk = std::fs::read(dir.path().join("vfs/files/x")).unwrap();
    assert_eq!(on_disk.len(), size);
    assert!(on_disk
        .iter()
        .enumerate()
        .all(|(i, b)| *b == (i & 255) as u8));
    let none = probe_write(&agent, path, size).await;
    assert!(
        none.starts_with("permission_denied: CapabilityRequired"),
        "{none}"
    );
    assert_eq!(
        std::fs::metadata(dir.path().join("vfs/files/x"))
            .unwrap()
            .len() as usize,
        size
    );
}
