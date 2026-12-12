//! pidroid-core's library never has Rolldown in its dependency graph (Phase 7 Task 5): Rolldown lives in
//! the converter alone (`libpidroid_convert.so`, the desktop `pidroid-convert` child). Cargo features are per
//! package, so one stray dependency of this package on `pidroid-convert` (which turns on
//! `pidroid-bundle/build`) would build Rolldown into the library's graph and link some of it into
//! `libpidroid_core.so` (measured: 10 symbols and 0.9 MB). `convert-child` keeps it off for the Android
//! builds; `scripts/release-check.sh` greps the built library as well.

use std::process::Command;

fn tree(args: &[&str]) -> String {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "tree",
            "--locked",
            "-p",
            "pidroid-core",
            "-e",
            "normal",
            "--prefix",
            "none",
        ])
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf-8")
}

#[test]
fn the_library_graph_has_no_rolldown() {
    // The control: with the child on, the graph does hold the converter and Rolldown.
    let with_child = tree(&["--features", "convert-child"]);
    assert!(
        with_child.contains("rolldown v"),
        "the control reads nothing:\n{with_child}"
    );
    for features in [&[][..], &["--features", "test-hooks"][..]] {
        let graph = tree(features);
        assert!(
            !graph.contains("rolldown"),
            "{features:?}: Rolldown is in pidroid-core's graph"
        );
        assert!(
            !graph.contains("pidroid-convert v"),
            "{features:?}: pidroid-convert is in pidroid-core's graph"
        );
    }
}
