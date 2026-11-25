//! Pi Durable's own storage conformance suite, run inside the embedded runtime against
//! `SqliteStorage` over the locked-down host facade (Task 7).

use std::sync::Arc;
use std::time::Duration;

use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::{CpuAccount, RuntimeHandle, RuntimeLimits};
use pidroid_core::storage::SqliteHost;
use serde_json::Value;

const BUNDLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime-js/dist/conformance.mjs"
);

#[tokio::test]
async fn durable_storage_conformance() {
    let source = std::fs::read_to_string(BUNDLE).unwrap_or_else(|e| {
        panic!("{BUNDLE}: {e}. Run `npm run build:conformance` in runtime-js first")
    });
    let dir = tempfile::tempdir().unwrap();
    let limits = RuntimeLimits::default();
    let cpu = CpuAccount::new(&limits);
    let policy = tempfile::tempdir().unwrap();
    let audit = PolicyStore::open(&policy.path().join("policy.db")).unwrap();
    let host = Arc::new(SqliteHost::new(
        dir.path().to_path_buf(),
        cpu.clone(),
        audit,
    ))
    .host_fns();
    let rt = RuntimeHandle::spawn_with_cpu(limits, host, cpu).unwrap();
    rt.load_module("conformance", source).await.unwrap();
    let out = tokio::time::timeout(
        Duration::from_secs(600),
        rt.call("conformance", "runStorageConformance", "[]".into()),
    )
    .await
    .expect("conformance did not finish within 600 s")
    .unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    let passed = v["passed"].as_u64().expect("passed count");
    let failed = v["failed"].as_array().expect("failed list");
    for f in failed {
        eprintln!("FAILED {}: {}", f["name"], f["error"]);
    }
    eprintln!("conformance: {passed} passed, {} failed", failed.len());
    assert!(passed > 0, "no conformance cases ran");
    assert!(
        failed.is_empty(),
        "{} conformance case(s) failed",
        failed.len()
    );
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

/// `build.rs` embeds `agent.mjs`, and tests load `conformance.mjs`; a stale bundle silently
/// tests old JS. Both must be at least as new as everything under `runtime-js/src`.
#[test]
fn conformance_bundle_fresh() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js");
    let newest_src = newest_mtime(&root.join("src"));
    for name in ["conformance.mjs", "agent.mjs"] {
        let p = root.join("dist").join(name);
        let m = std::fs::metadata(&p)
            .and_then(|m| m.modified())
            .unwrap_or_else(|_| panic!("stale dist: run scripts/test.sh ({name} missing)"));
        assert!(
            m >= newest_src,
            "stale dist: run scripts/test.sh ({name} older than runtime-js/src)"
        );
    }
}
