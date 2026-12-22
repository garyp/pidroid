//! pi-codemode's own cases for `RemoteCodemodeSandbox`, run inside the Agent's runtime against
//! PiDroid's remote (plan 2c Task 2): upstream's `deterministic.test.ts` L108–366 on the remote
//! backend, `portable.test.ts` L60–130 and (1.8.0) `sandbox.test.ts` L97–122, ported in
//! `runtime-js/src/conformance.ts`
//! (`codemodeConformance`). Upstream's host class (`CodemodeSandboxBase`) runs unmodified in the
//! bundle; the VM runs in a `pidroid-codemode` child driven by `CodemodeHost`.

use crate::common;

use std::time::Duration;

use common::test_config;
use pidroid_core::agent::Agent;
use serde_json::Value;

const BUNDLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime-js/dist/conformance.mjs"
);

/// No request reaches it; this agent never makes a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// Upstream's 14 deterministic cases, 4 remote cases and 4 sandbox cases (pi-codemode 1.8.0's
/// local `tools`/`console` declarations).
const CASES: usize = 22;

#[tokio::test]
async fn codemode_remote_conformance() {
    let source = std::fs::read_to_string(BUNDLE).unwrap_or_else(|e| {
        panic!("{BUNDLE}: {e}. Run `npm run build:conformance` in runtime-js first")
    });
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.limits.cpu_slice = pidroid_core::conformance::CONFORMANCE_CPU_SLICE;
    let agent = Agent::start(cfg).await.unwrap();
    agent
        .debug_load_module("conformance", &source)
        .await
        .unwrap();
    let out = tokio::time::timeout(
        Duration::from_secs(600),
        agent.debug_call("conformance", "codemodeConformance", "[]"),
    )
    .await
    .expect("the cases finish within 10 minutes")
    .unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    let failed = v["failed"].as_array().unwrap();
    for f in failed {
        eprintln!(
            "FAILED {}: {}",
            f["name"],
            f["error"].as_str().unwrap_or_default()
        );
    }
    assert!(failed.is_empty(), "{} case(s) failed", failed.len());
    let generated = v["generated"].as_array().unwrap();
    assert_eq!(generated.len(), CASES, "{generated:?}");
    assert_eq!(v["passed"], v["generated"]);
    eprintln!("codemode conformance: {CASES} passed");
}
