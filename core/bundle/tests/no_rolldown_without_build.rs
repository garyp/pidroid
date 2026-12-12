//! Rolldown lives only in libpidroid_convert.so: with the default features, `pidroid-bundle`'s graph holds no
//! `rolldown*` crate, and the data model still builds.

use std::process::Command;

fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(env!("CARGO_MANIFEST_DIR"));
    c
}

fn tree(features: &[&str]) -> String {
    let mut c = cargo();
    c.args([
        "tree",
        "-p",
        "pidroid-bundle",
        "-e",
        "normal",
        "--prefix",
        "none",
        "--locked",
        "--offline",
    ]);
    c.args(features);
    let out = c.output().expect("cargo tree runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn no_rolldown_without_build() {
    let default = tree(&[]);
    let rolldown: Vec<&str> = default
        .lines()
        .filter(|l| l.starts_with("rolldown") || l.starts_with("oxc"))
        .collect();
    assert!(
        rolldown.is_empty(),
        "default features pull in: {rolldown:?}"
    );

    // Control: the same query sees Rolldown with the feature on.
    let with_build = tree(&["--features", "build"]);
    assert!(
        with_build.lines().any(|l| l.starts_with("rolldown v1.5.0")),
        "{with_build}"
    );
}

#[test]
fn data_model_builds_without_build() {
    let out = cargo()
        .args([
            "check",
            "-p",
            "pidroid-bundle",
            "--lib",
            "--locked",
            "--offline",
        ])
        .output()
        .expect("cargo check runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
