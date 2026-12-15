//! Test-only: Pi Durable's conformance suites, shared by the Linux integration tests
//! (`tests/env_conformance.rs`, `tests/storage_conformance.rs`) and the Android self-tests
//! (`jni/debug.rs`). The suites live in `runtime-js/dist/conformance.mjs`, passed in as source.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::agent::Agent;
use crate::datadir::DataDir;
use crate::policy::PolicyStore;
use crate::runtime::{RuntimeHandle, RuntimeLimits};
use crate::storage::SqliteHost;

/// Durable's exec cases: `exec` is unsupported in v1, so these are the expected failures
/// (owner answer 1), verbatim from pi-durable 1.6.1 (unchanged since 1.6.0).
pub const EXEC_CASES: [&str; 6] = [
    "argv exec passes arguments to the program without shell parsing",
    "exec reports the stream of every chunk in both forms",
    "argv exec honors cwd and exit codes",
    "argv exec reports missing programs and empty argv as spawn errors",
    "windowed exec keeps the exact tail and counts what it skips",
    "argv exec distinguishes timeout from abort",
];

/// Cases the suite does not generate with `symlinks: false` (ruling R-a).
pub const SYMLINK_CASES: [&str; 3] = [
    "listFiles lists symbolic links without following them",
    "binary reader follows symlinks unless noFollow refuses the final one",
    "watch reports changes to the file a watched symbolic link points to",
];

/// Durable's storage suite: how many cases a full run passes (pi-durable 1.8.0
/// `dist/testing/storage-conformance.js`: 1.7.0's "keeps indexed string identities lossless" case is gone).
pub const STORAGE_CASES: u64 = 32;

/// How long one suite may run.
const SUITE_TIMEOUT: Duration = Duration::from_secs(600);
/// The module name the bundle is loaded under.
const MODULE: &str = "conformance";

/// The CPU slice of a runtime that loads the conformance bundle. Evaluating the bundle takes
/// about as much CPU as the default 2 s slice allows, and a loaded host stretches it past that.
pub const CONFORMANCE_CPU_SLICE: Duration = Duration::from_secs(20);

/// Loads `source` (the conformance bundle) into `agent`'s runtime and runs Durable's
/// `ExecutionEnv` suite (watches on) against the agent's VFS. Returns the suite's result:
/// `{generated, passed, expectedFailures, skipped, failed: [{name, error}]}`.
pub async fn run_env_conformance(agent: &Agent, source: &str) -> Result<Value, String> {
    agent
        .debug_load_module(MODULE, source)
        .await
        .map_err(|e| format!("loading the conformance bundle: {e}"))?;
    let out = tokio::time::timeout(
        SUITE_TIMEOUT,
        agent.debug_call(MODULE, "runEnvConformance", r#"[{"watch":true}]"#),
    )
    .await
    .map_err(|_| format!("env conformance did not finish within {SUITE_TIMEOUT:?}"))?
    .map_err(|e| format!("env conformance: {e}"))?;
    serde_json::from_str(&out).map_err(|e| format!("env conformance result: {e}: {out}"))
}

fn names(v: &Value, key: &str) -> Result<BTreeSet<String>, String> {
    v[key]
        .as_array()
        .ok_or_else(|| format!("{key}: expected an array, got {}", v[key]))?
        .iter()
        .map(|n| {
            n.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{key}: not a case name: {n}"))
        })
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Checks an env conformance result exactly (owner answer 1): nothing failed or was skipped,
/// the expected failures are exactly [`EXEC_CASES`], every other generated case passed (the
/// eight watch cases included), no [`SYMLINK_CASES`] case was generated and the four
/// `listFiles` cases were. Returns a one-line summary, or what is wrong.
pub fn check_env_result(v: &Value) -> Result<String, String> {
    let failed = v["failed"]
        .as_array()
        .ok_or_else(|| format!("failed: expected an array, got {}", v["failed"]))?;
    if !failed.is_empty() {
        let list: Vec<String> = failed
            .iter()
            .map(|f| format!("{}: {}", f["name"], f["error"]))
            .collect();
        return Err(format!(
            "{} case(s) failed: {}",
            failed.len(),
            list.join("; ")
        ));
    }
    let generated = names(v, "generated")?;
    let passed = names(v, "passed")?;
    let expected_failures = names(v, "expectedFailures")?;
    let skipped = names(v, "skipped")?;
    let exec = set(&EXEC_CASES);
    if expected_failures != exec {
        return Err(format!(
            "expected failures are not the exec cases: {expected_failures:?}"
        ));
    }
    let want_passed: BTreeSet<String> = generated.difference(&exec).cloned().collect();
    if passed != want_passed {
        let missing: Vec<_> = want_passed.difference(&passed).collect();
        let extra: Vec<_> = passed.difference(&want_passed).collect();
        return Err(format!(
            "passed is not every other generated case: missing {missing:?}, extra {extra:?}"
        ));
    }
    if !skipped.is_empty() {
        return Err(format!("skipped: {skipped:?}"));
    }
    let watch = passed.iter().filter(|n| n.starts_with("watch ")).count();
    if watch != 8 {
        return Err(format!("{watch} watch cases passed, not Durable's eight"));
    }
    if let Some(name) = SYMLINK_CASES.iter().find(|n| generated.contains(**n)) {
        return Err(format!("{name:?} was generated"));
    }
    let list_files = generated
        .iter()
        .filter(|n| n.starts_with("listFiles "))
        .count();
    if list_files != 4 {
        return Err(format!("{list_files} listFiles cases generated, not four"));
    }
    Ok(format!(
        "{} generated, {} passed, {} expected failures (exec), 0 skipped, 0 failed",
        generated.len(),
        passed.len(),
        expected_failures.len()
    ))
}

/// Runs Durable's storage suite in a fresh runtime over the SQLite facade in data directory
/// `dir`: the directory is opened with [`DataDir::open`], so its lock is held for the whole
/// run (a directory another holder has open is refused: "data directory is locked"), and
/// denials are audited to its own `policy/policy.db`. Returns `{passed, failed: [{name, error}]}`.
pub async fn run_storage_conformance(dir: &Path, source: String) -> Result<Value, String> {
    let data_dir =
        Arc::new(DataDir::open(dir.to_path_buf()).map_err(|e| format!("{}: {e}", dir.display()))?);
    let audit = PolicyStore::in_data_dir(data_dir.clone()).map_err(|e| e.to_string())?;
    let host = Arc::new(SqliteHost::in_data_dir(data_dir, audit)).host_fns();
    let limits = RuntimeLimits {
        cpu_slice: CONFORMANCE_CPU_SLICE,
        ..RuntimeLimits::default()
    };
    let rt = RuntimeHandle::spawn(limits, host).map_err(|e| e.to_string())?;
    let out = async {
        rt.load_module(MODULE, source)
            .await
            .map_err(|e| format!("loading the conformance bundle: {e}"))?;
        tokio::time::timeout(
            SUITE_TIMEOUT,
            rt.call(MODULE, "runStorageConformance", "[]".into()),
        )
        .await
        .map_err(|_| format!("storage conformance did not finish within {SUITE_TIMEOUT:?}"))?
        .map_err(|e| format!("storage conformance: {e}"))
    }
    .await;
    // Drops the host table, and with it the data directory's lock.
    rt.shutdown().await;
    let out = out?;
    serde_json::from_str(&out.json).map_err(|e| format!("storage conformance result: {e}"))
}

/// Checks a storage conformance result exactly: nothing failed and exactly [`STORAGE_CASES`]
/// cases passed. Returns a one-line summary, or what is wrong.
pub fn check_storage_result(v: &Value) -> Result<String, String> {
    let passed = v["passed"]
        .as_u64()
        .ok_or_else(|| format!("passed: expected a count, got {}", v["passed"]))?;
    let failed = v["failed"]
        .as_array()
        .ok_or_else(|| format!("failed: expected an array, got {}", v["failed"]))?;
    if !failed.is_empty() {
        let list: Vec<String> = failed
            .iter()
            .map(|f| format!("{}: {}", f["name"], f["error"]))
            .collect();
        return Err(format!(
            "{} case(s) failed: {}",
            failed.len(),
            list.join("; ")
        ));
    }
    if passed != STORAGE_CASES {
        return Err(format!("{passed} cases passed, not {STORAGE_CASES}"));
    }
    Ok(format!("{passed} passed, 0 failed"))
}

/// `PRAGMA compile_options` of the linked SQLite, from an in-memory connection.
pub fn sqlite_compile_options() -> Vec<String> {
    let read = || -> rusqlite::Result<Vec<String>> {
        let conn = rusqlite::Connection::open_in_memory()?;
        let mut stmt = conn.prepare("PRAGMA compile_options")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect()
    };
    read().unwrap_or_else(|e| vec![format!("error: {e}")])
}
