//! The workspace carries exactly one copy of oxc, 0.162.0: Rolldown 1.5.0 (the on-device bundler,
//! Phase 7) depends on oxc 0.162.0, and a second copy would link twice.

use std::process::Command;

#[test]
fn one_oxc_in_the_tree() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo metadata runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).expect("utf-8");
    let meta: serde_json::Value = serde_json::from_str(&text).expect("json");
    let versions: Vec<&str> = meta["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .filter(|p| p["name"] == "oxc")
        .map(|p| p["version"].as_str().expect("version"))
        .collect();
    assert_eq!(versions, ["0.162.0"], "oxc copies in the tree");
}
