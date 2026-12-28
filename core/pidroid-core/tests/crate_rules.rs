//! Rules about the workspace's crates that no type can state (Phase 4 Task 3).
//!
//! `pidroid-runtime` (the JS runtime, its shims, the boundary encoding and the agent bundle) runs
//! in an isolated process of its own, so it must never link `pidroid-core`, as `pidroid-codemode`
//! must not (`core/codemode/Cargo.toml`).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// Rust keeps `pidroid-core` out of `pidroid-runtime`'s resolved dependency graph, directly or
/// through any other crate, on every target.
#[test]
fn runtime_crate_never_depends_on_core() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--manifest-path"])
        .arg(&manifest)
        .output()
        .expect("run cargo metadata");
    assert!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).expect("cargo metadata is JSON");
    let name_of: HashMap<&str, &str> = meta["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .map(|p| {
            (
                p["id"].as_str().expect("id"),
                p["name"].as_str().expect("name"),
            )
        })
        .collect();
    let deps: HashMap<&str, Vec<&str>> = meta["resolve"]["nodes"]
        .as_array()
        .expect("resolve nodes")
        .iter()
        .map(|n| {
            let id = n["id"].as_str().expect("node id");
            let deps = n["dependencies"]
                .as_array()
                .expect("node dependencies")
                .iter()
                .map(|d| d.as_str().expect("dependency id"))
                .collect();
            (id, deps)
        })
        .collect();
    let root = name_of
        .iter()
        .find(|(_, name)| **name == "pidroid-runtime")
        .map(|(id, _)| *id)
        .expect("the workspace has pidroid-runtime");
    let mut seen = HashSet::from([root]);
    let mut todo = vec![root];
    while let Some(id) = todo.pop() {
        for dep in &deps[id] {
            assert_ne!(
                name_of[dep], "pidroid-core",
                "pidroid-runtime depends on pidroid-core (through {})",
                name_of[id]
            );
            if seen.insert(dep) {
                todo.push(dep);
            }
        }
    }
    assert!(seen.len() > 1, "pidroid-runtime resolved no dependencies");
}

/// The runtime reports the Pi Durable version `runtime-js/package.json` pins, read at build time
/// from the installed package.
#[test]
fn durable_version_is_pinned() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/package.json");
    let text = std::fs::read_to_string(&path).expect("read runtime-js/package.json");
    let package: Value = serde_json::from_str(&text).expect("package.json is JSON");
    let pin = package["dependencies"]["@earendil-works/pi-durable"]
        .as_str()
        .expect("runtime-js pins @earendil-works/pi-durable");
    assert_eq!(pin, "1.12.0");
    assert_eq!(pidroid_runtime::bundle::DURABLE_VERSION, pin);
}
