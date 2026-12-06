//! Pi Durable's own storage conformance suite, run inside the embedded runtime against
//! `SqliteStorage` over the locked-down host facade (Task 7). The runner is shared with the
//! Android self-tests (`pidroid_core::conformance`).

use pidroid_core::conformance::{check_storage_result, run_storage_conformance, STORAGE_CASES};
use pidroid_core::datadir::DataDir;
use serde_json::{json, Value};

const BUNDLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime-js/dist/conformance.mjs"
);

fn bundle_source() -> String {
    std::fs::read_to_string(BUNDLE).unwrap_or_else(|e| {
        panic!("{BUNDLE}: {e}. Run `npm run build:conformance` in runtime-js first")
    })
}

/// Asserts a run passed exactly as the Android self-test checks it ([`check_storage_result`]).
fn assert_passed(v: &Value) {
    match check_storage_result(v) {
        Ok(summary) => eprintln!("conformance: {summary}"),
        Err(e) => panic!("storage conformance: {e}"),
    }
}

/// [`check_storage_result`] wants exactly [`STORAGE_CASES`] passes and no failure.
#[test]
fn check_storage_result_is_exact() {
    let ok = json!({ "passed": STORAGE_CASES, "failed": [] });
    assert!(check_storage_result(&ok).is_ok());
    let fewer = json!({ "passed": STORAGE_CASES - 1, "failed": [] });
    assert!(check_storage_result(&fewer).unwrap_err().contains("not 32"));
    let failed = json!({ "passed": STORAGE_CASES, "failed": [{ "name": "x", "error": "e" }] });
    assert!(check_storage_result(&failed)
        .unwrap_err()
        .contains("1 case(s) failed"));
    assert!(check_storage_result(&json!({ "failed": [] })).is_err());
}

#[tokio::test]
async fn durable_storage_conformance() {
    let dir = tempfile::tempdir().unwrap();
    let v = run_storage_conformance(dir.path(), bundle_source())
        .await
        .unwrap();
    assert_passed(&v);
    assert!(
        dir.path().join("policy/policy.db").exists(),
        "denials are audited to the directory's own policy.db"
    );
}

/// The run holds the data directory's lock (1a carry-over, Q13): a directory another holder
/// has open is refused, and once it is released a run succeeds and releases it again.
#[tokio::test]
async fn storage_policy_db_is_locked() {
    let dir = tempfile::tempdir().unwrap();
    let guard = DataDir::open(dir.path().to_path_buf()).unwrap();
    let err = run_storage_conformance(dir.path(), bundle_source())
        .await
        .unwrap_err();
    assert!(err.contains("locked"), "{err}");
    drop(guard);
    let v = run_storage_conformance(dir.path(), bundle_source())
        .await
        .unwrap();
    assert_passed(&v);
    DataDir::open(dir.path().to_path_buf()).expect("the run released the lock");
}

/// The newest mtime of any file under `dir`.
fn newest_mtime(dir: &std::path::Path) -> std::time::SystemTime {
    let mut newest = std::time::SystemTime::UNIX_EPOCH;
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        let t = if path.is_dir() {
            newest_mtime(&path)
        } else {
            std::fs::metadata(&path).unwrap().modified().unwrap()
        };
        newest = newest.max(t);
    }
    newest
}

/// `build.rs` embeds the agent bundle (`dist/agent/`: the entry and its chunks), and tests load
/// `conformance.mjs`; a stale bundle silently tests old JS. Each must be at least as new as
/// everything under `runtime-js/src` (the agent bundle by its newest file).
#[test]
fn conformance_bundle_fresh() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js");
    let newest_src = newest_mtime(&root.join("src"));
    for name in ["conformance.mjs", "agent"] {
        let p = root.join("dist").join(name);
        if !p.exists() {
            panic!("stale dist: run scripts/test.sh ({name} missing)");
        }
        let m = if p.is_dir() {
            newest_mtime(&p)
        } else {
            std::fs::metadata(&p).unwrap().modified().unwrap()
        };
        assert!(
            m >= newest_src,
            "stale dist: run scripts/test.sh ({name} older than runtime-js/src)"
        );
    }
}
