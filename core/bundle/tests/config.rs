//! `runtime-js/build-config.json` holds the constants `build.mjs` and `build-plugin.mjs` still have.

use std::process::Command;

mod common;

#[test]
fn config_matches_build_plugin() {
    let root = common::runtime_js();
    if !root.join("node_modules").is_dir() {
        eprintln!("SKIPPED: runtime-js/node_modules is absent (run `npm ci` in runtime-js); build-plugin.mjs imports esbuild");
        return;
    }
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/config_matches_build_plugin.mjs");
    let out = Command::new("node")
        .arg(&script)
        .current_dir(&root)
        .output();
    match out {
        Err(e) => eprintln!("SKIPPED: node is not available: {e}"),
        Ok(out) => assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    }
}
