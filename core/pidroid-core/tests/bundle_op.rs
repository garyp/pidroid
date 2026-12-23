//! `Converter::bundle` through the real child process: Rolldown runs in
//! `pidroid-convert`, capped and killable, never in this process.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use pidroid_bundle::Tree;
use pidroid_convert_wire::{BUNDLE_DEADLINE, BUNDLE_MAX_INPUT};
use pidroid_core::convert::{BundleError, ChildRunner, Converter};

const CHILD: &str = env!("CARGO_BIN_EXE_pidroid-convert");

fn runner() -> ChildRunner {
    ChildRunner::new(CHILD)
}

/// The real base tree (`runtime-js/dist/base`: `src`, the `node_modules` closure and the
/// config, the 1,272 files the phone holds), or None with a message; `PIDROID_REQUIRE_REAL_TREE=1`
/// (scripts/test.sh) makes a skip a failure.
fn real_tree() -> Option<Tree> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/base");
    let tree = if root.join("src").is_dir() {
        Tree::from_dir(&root, None).ok()
    } else {
        None
    };
    if tree.is_none() {
        if std::env::var("PIDROID_REQUIRE_REAL_TREE").as_deref() == Ok("1") {
            panic!(
                "PIDROID_REQUIRE_REAL_TREE=1 and runtime-js/dist/base is not built (npm run build)"
            );
        }
        eprintln!("SKIPPED: runtime-js is not built");
    }
    tree
}

fn tiny_tree(entry: &str) -> Tree {
    let config = serde_json::json!({
        "shims": {}, "inject": [],
        "pidroidModules": {"surface": ["ext"], "device": ["ext"], "html": ["ext"]},
        "publicBuiltins": [], "virtualSpecs": [], "stampedPackages": [],
        "banned": [], "required": [], "noSideEffects": [], "browserBuilds": [], "preludeMarker": "(function (bridge,"
    });
    let mut tree = Tree::default();
    tree.files.insert(
        "build-config.json".into(),
        serde_json::to_vec(&config).unwrap(),
    );
    tree.files
        .insert("src/entry.ts".into(), entry.as_bytes().to_vec());
    tree
}

#[test]
fn bundle_through_the_child_builds() {
    let tree = tiny_tree("export const x: number = 1;\n");
    let out = runner()
        .bundle(&tree.to_tar(), BUNDLE_DEADLINE)
        .expect("builds");
    assert_eq!(out.entry, "agent.mjs");
    assert!(String::from_utf8_lossy(&out.entry_source).contains("export"));
}

#[test]
fn bundle_refusal_carries_the_build_error() {
    let tree = tiny_tree("import './nope.ts';\n");
    match runner().bundle(&tree.to_tar(), BUNDLE_DEADLINE) {
        Err(BundleError::Refused(e)) => assert!(e.contains("src/nope.ts"), "{e}"),
        other => panic!("{other:?}"),
    }
}

/// An address space cap under which the converter starts, loads the tar and builds a tiny tree, but
/// not the real one (the real build needs about 1 GiB of address space).
const TIGHT_CAP: u64 = 512 << 20;

#[test]
fn bundle_killed_by_memory_cap_is_killed_not_refused() {
    let Some(tree) = real_tree() else { return };
    let tar = tree.to_tar();
    // The same tree builds under the op's own cap, so nothing else is wrong with it.
    runner()
        .bundle(&tar, BUNDLE_DEADLINE)
        .expect("the real tree builds under the op's own cap");
    // Under the tight cap the child gets past loading and the runtime's start (a tiny tree builds), so
    // the real tree's kill is the build's memory, not the loader's.
    runner()
        .with_memory(TIGHT_CAP)
        .bundle(
            &tiny_tree("export const x = 1;\n").to_tar(),
            BUNDLE_DEADLINE,
        )
        .expect("a tiny tree builds under the tight cap");
    let got = runner()
        .with_memory(TIGHT_CAP)
        .bundle(&tar, BUNDLE_DEADLINE);
    assert_eq!(got.map(|_| ()), Err(BundleError::Killed));
}

/// Caps well under the real tree's build, at which the converter and its build threads still
/// start. Where memory runs out under them (reading the tar, or the build) depends on the host and
/// on how many allocator arenas its threads have reserved, so the test tries several.
const SMALL_CAPS: [u64; 4] = [224 << 20, 256 << 20, 288 << 20, 352 << 20];

#[test]
fn bundle_out_of_memory_before_the_build_is_killed_not_refused() {
    let Some(tree) = real_tree() else { return };
    let tar = tree.to_tar();
    // Running out of memory is a kill wherever it happens, reading the tree and the build's start
    // included; a refusal would read as an error in the tree.
    for cap in SMALL_CAPS {
        let got = runner().with_memory(cap).bundle(&tar, BUNDLE_DEADLINE);
        assert_eq!(got.map(|_| ()), Err(BundleError::Killed), "cap {cap}");
    }
}

#[test]
fn bundle_too_large_a_tar_is_refused_before_it_is_sent() {
    let big = vec![0u8; BUNDLE_MAX_INPUT + 1];
    match runner().bundle(&big, Duration::from_secs(5)) {
        Err(BundleError::Refused(e)) => assert!(e.contains("at most"), "{e}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn bundle_child_refuses_a_cut_input() {
    // Over the cap the child exits 3 (a cut tar would be a wrong build), as for a transpile.
    let mut child = Command::new(CHILD)
        .args(["bundle", "1000000"])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("starts");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&vec![0u8; BUNDLE_MAX_INPUT + 1]);
    });
    let out = child.wait_with_output().expect("exits");
    let _ = writer.join();
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("input over"), "{err}");
    assert!(out.stdout.is_empty());
}

#[test]
fn bundle_without_a_converter_is_unavailable() {
    match ChildRunner::new("/nonexistent/pidroid-convert")
        .bundle(&tiny_tree("export {};\n").to_tar(), Duration::from_secs(5))
    {
        Err(BundleError::Unavailable(_)) => {}
        other => panic!("{other:?}"),
    }
}
