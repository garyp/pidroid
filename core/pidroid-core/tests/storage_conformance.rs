//! Pi Durable's own storage conformance suite, run inside the embedded runtime against
//! `SqliteStorage` over the locked-down host facade (Task 7).

use std::sync::Arc;
use std::time::Duration;

use pidroid_core::runtime::{RuntimeHandle, RuntimeLimits};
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
    let host = Arc::new(SqliteHost::new(dir.path().to_path_buf())).host_fns();
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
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
