//! `Converter::bundle` through the real child process: Rolldown runs in
//! `pidroid-convert`, capped and killable, never in this process.

use std::io::{Cursor, Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use pidroid_bundle::Tree;
use pidroid_convert_wire::{BUNDLE_DEADLINE, BUNDLE_MAX_INPUT, UNCAPPED};
use pidroid_core::convert::{
    BundleError, ChildRunner, ConvertError, Converter, Op, BUNDLE_MAX_OUTPUT_BYTES,
};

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

/// Longer than any conversion here takes, the converter's start included.
const PATIENT: Duration = Duration::from_secs(60);

fn streamed(
    runner: &ChildRunner,
    max_out: usize,
    input: Vec<u8>,
    stall: Duration,
) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    runner
        .open(Op::Bundle { max_out }, Box::new(Cursor::new(input)), stall)
        .expect("opens")
        .read_to_end(&mut out)?;
    Ok(out)
}

#[test]
fn a_streamed_bundle_gives_the_bytes_of_a_whole_one() {
    let tar = tiny_tree("export const x: number = 1;\n").to_tar();
    let max_out = BUNDLE_MAX_OUTPUT_BYTES;
    let whole = runner()
        .run(Op::Bundle { max_out }, &tar, max_out + 2, PATIENT)
        .expect("runs");
    let pieces = streamed(&runner(), max_out, tar, PATIENT).expect("streams");
    assert_eq!(pieces, whole);
}

#[test]
fn a_streamed_converter_that_dies_is_an_error_not_an_end() {
    // Too little memory for the converter to load the tree.
    let tar = tiny_tree("export const x = 1;\n").to_tar();
    let err = streamed(
        &runner().with_memory(8 << 20),
        BUNDLE_MAX_OUTPUT_BYTES,
        tar,
        PATIENT,
    )
    .expect_err("the converter cannot run in 8 MiB");
    let inner = err.get_ref().and_then(|e| e.downcast_ref::<ConvertError>());
    assert!(matches!(inner, Some(ConvertError::Crashed(_))), "{err:?}");
}

#[test]
fn a_streamed_bundle_keeps_the_input_cap_unless_uncapped() {
    // Two files the build never reads, together over the cap.
    let mut tree = tiny_tree("export const x = 1;\n");
    for name in ["src/a.bin", "src/b.bin"] {
        tree.files
            .insert(name.into(), vec![0; BUNDLE_MAX_INPUT / 2 + 1]);
    }
    let tar = tree.to_tar();
    let err = streamed(&runner(), BUNDLE_MAX_OUTPUT_BYTES, tar.clone(), PATIENT)
        .expect_err("over the cap");
    assert!(err.to_string().contains("input over"), "{err}");
    let out = streamed(&runner(), UNCAPPED, tar, PATIENT).expect("uncapped");
    assert_eq!(out.first(), Some(&pidroid_convert_wire::BUNDLED), "built");
}

/// A stand-in converter that says its pid in `pid` and then does nothing.
#[cfg(unix)]
fn sleeper(dir: &std::path::Path) -> (ChildRunner, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let (exe, pid) = (dir.join("converter.sh"), dir.join("pid"));
    let script = format!(
        "#!/bin/sh\necho $$ > {}\nexec /bin/sleep 600\n",
        pid.display()
    );
    std::fs::write(&exe, script).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    (ChildRunner::new(exe), pid)
}

#[cfg(unix)]
#[test]
fn a_streamed_converter_that_writes_nothing_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let (runner, _) = sleeper(dir.path());
    let started = std::time::Instant::now();
    let err = streamed(
        &runner,
        BUNDLE_MAX_OUTPUT_BYTES,
        Vec::new(),
        Duration::from_millis(500),
    )
    .expect_err("nothing comes");
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut, "{err}");
    assert!(started.elapsed() >= Duration::from_millis(500));
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[cfg(target_os = "linux")]
#[test]
fn dropping_the_stream_leaves_no_child() {
    let dir = tempfile::tempdir().unwrap();
    let (runner, pid_file) = sleeper(dir.path());
    let op = Op::Bundle {
        max_out: BUNDLE_MAX_OUTPUT_BYTES,
    };
    let reader = runner
        .open(op, Box::new(std::io::empty()), PATIENT)
        .expect("opens");
    let started = std::time::Instant::now();
    let pid = loop {
        let text = std::fs::read_to_string(&pid_file).unwrap_or_default();
        if text.ends_with('\n') {
            break text.trim().to_string();
        }
        assert!(started.elapsed() < PATIENT, "the child never started");
        std::thread::sleep(Duration::from_millis(5));
    };
    let proc = std::path::PathBuf::from(format!("/proc/{pid}"));
    assert!(proc.exists());
    drop(reader);
    // Killed and reaped: not even a zombie is left.
    assert!(!proc.exists(), "process {pid} is still there");
}
