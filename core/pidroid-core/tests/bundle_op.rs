//! `Converter::bundle` through the real child process: Rolldown runs in
//! `pidroid-convert`, capped and killable, never in this process.

use std::io::{Cursor, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pidroid_bundle::Tree;
use pidroid_convert_wire::{BUNDLE_DEADLINE, BUNDLE_MAX_INPUT, UNCAPPED};
use pidroid_core::convert::{
    bundle_memory_need, BundleError, BundleInput, ChildRunner, ConvertError, Converter, Op,
    BUNDLE_MAX_OUTPUT_BYTES,
};
use pidroid_core::disk_space::DiskSpace;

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
        .args(["bundle", "1000000", "0"])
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
        .open(
            Op::Bundle { max_out, memory: 0 },
            Box::new(Cursor::new(input)),
            stall,
        )
        .expect("opens")
        .read_to_end(&mut out)?;
    Ok(out)
}

#[test]
fn a_streamed_bundle_gives_the_bytes_of_a_whole_one() {
    let tar = tiny_tree("export const x: number = 1;\n").to_tar();
    let max_out = BUNDLE_MAX_OUTPUT_BYTES;
    let whole = runner()
        .run(
            Op::Bundle { max_out, memory: 0 },
            &tar,
            max_out + 2,
            PATIENT,
        )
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
        memory: 0,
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

/// The memory a bundle is refused or stopped for: what it was thought to need and what was free.
fn memory_of(got: Result<(), BundleError>) -> (u64, u64, bool) {
    match got {
        Err(BundleError::Memory {
            needed,
            free,
            started,
        }) => (needed, free, started),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_set_that_cannot_fit_is_refused_at_once_with_both_numbers() {
    // No converter is there to start: the refusal comes first.
    let runner = ChildRunner::new("/nonexistent/pidroid-convert").with_free_memory(10 << 20);
    let tar = vec![0u8; 1 << 20];
    let (needed, free, started) = memory_of(runner.bundle_of(&tar, 1, PATIENT).map(drop));
    assert_eq!(
        (needed, free, started),
        (bundle_memory_need(tar.len() as u64, 1), 10 << 20, false)
    );
    let said = BundleError::Memory {
        needed,
        free,
        started,
    }
    .to_string();
    assert!(said.contains("30 MB") && said.contains("10 MB"), "{said}");
}

#[test]
fn a_set_of_packages_is_estimated_at_48_bytes_a_byte() {
    assert_eq!(bundle_memory_need(1000, 0), 28_000);
    assert_eq!(bundle_memory_need(1000, 600), 400 * 28 + 600 * 48);
    assert_eq!(bundle_memory_need(u64::MAX, u64::MAX), u64::MAX);
}

#[cfg(target_os = "linux")]
#[test]
fn a_build_over_its_memory_limit_is_stopped_and_says_how_much() {
    let tar = tiny_tree("export const x = 1;\n").to_tar();
    // Enough by the estimate, far too little for the converter and its threads.
    let free = bundle_memory_need(tar.len() as u64, 1) + 1;
    let got = runner().with_free_memory(free).bundle_of(&tar, 1, PATIENT);
    let (needed, said_free, started) = memory_of(got.map(drop));
    assert_eq!((said_free, started), (free, true));
    assert!(needed < free);
}

#[test]
fn a_build_with_room_is_the_build_without_a_limit() {
    let tar = tiny_tree("export const x: number = 1;\n").to_tar();
    let limited = runner()
        .with_free_memory(4 << 30)
        .bundle_of(&tar, 1, PATIENT)
        .expect("builds");
    assert_eq!(limited, runner().bundle(&tar, PATIENT).expect("builds"));
}

fn to_file(
    runner: &ChildRunner,
    tar: Vec<u8>,
    disk: &DiskSpace,
    dir: &std::path::Path,
) -> Result<Vec<u8>, BundleError> {
    let size = BundleInput {
        bytes: tar.len() as u64,
        set_bytes: 0,
    };
    to_file_from(runner, Box::new(Cursor::new(tar)), size, disk, dir)
}

fn to_file_from(
    runner: &ChildRunner,
    input: Box<dyn Read + Send>,
    size: BundleInput,
    disk: &DiskSpace,
    dir: &std::path::Path,
) -> Result<Vec<u8>, BundleError> {
    let to = dir.join("bundle.out");
    let got = runner.bundle_to_file(input, size, &to, disk, PATIENT, None);
    match got {
        Ok(n) => {
            let out = std::fs::read(&to).expect("the file");
            assert_eq!(out.len() as u64, n);
            Ok(out)
        }
        Err(e) => {
            assert!(!to.exists(), "a failed build left {}", to.display());
            Err(e)
        }
    }
}

#[test]
fn a_bundle_to_a_file_holds_the_build_and_has_no_size_caps() {
    let dir = tempfile::tempdir().unwrap();
    // Over the cap on a build held in memory.
    let mut tree = tiny_tree("export const x = 1;\n");
    for name in ["src/a.bin", "src/b.bin"] {
        tree.files
            .insert(name.into(), vec![0; BUNDLE_MAX_INPUT / 2 + 1]);
    }
    let out = to_file(&runner(), tree.to_tar(), &DiskSpace::default(), dir.path()).expect("built");
    assert_eq!(out.first(), Some(&pidroid_convert_wire::BUNDLED));
    assert_eq!(out.last(), Some(&pidroid_convert_wire::COMPLETE));
}

#[test]
fn a_bundle_to_a_file_that_fails_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let disk = DiskSpace::default();
    let broken = tiny_tree("export const = ;\n").to_tar();
    let got = to_file(&runner(), broken, &disk, dir.path());
    assert!(matches!(got, Err(BundleError::Refused(_))), "{got:?}");
    let full = DiskSpace::new(|_| Ok(0));
    let tar = tiny_tree("export const x = 1;\n").to_tar();
    let got = to_file(&runner(), tar.clone(), &full, dir.path());
    assert!(
        matches!(&got, Err(BundleError::Unavailable(m)) if m.contains("storage")),
        "{got:?}"
    );
    let got = to_file(
        &runner().with_memory(8 << 20),
        tar.clone(),
        &disk,
        dir.path(),
    );
    assert_eq!(got.map(drop), Err(BundleError::Killed));
    let small = runner().with_free_memory(1);
    let size = BundleInput {
        bytes: tar.len() as u64,
        set_bytes: 1,
    };
    let got = to_file_from(&small, Box::new(Cursor::new(tar)), size, &disk, dir.path());
    memory_of(got.map(drop));
}

/// A converter that exits as a Rust panic does.
#[cfg(unix)]
#[test]
fn a_panic_under_a_memory_limit_is_still_a_refusal() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("panics.sh");
    std::fs::write(&exe, "#!/bin/sh\ncat >/dev/null\necho boom >&2\nexit 101\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let got = ChildRunner::new(exe)
        .with_free_memory(1 << 30)
        .bundle_of(b"tar", 1, PATIENT);
    assert!(matches!(got, Err(BundleError::Refused(_))), "{got:?}");
}

/// Wherever under its limit a build runs out, it says memory, never that the source is at fault:
/// an allocator that panics for it is a kill as one that aborts is.
#[cfg(target_os = "linux")]
#[test]
fn a_real_build_that_runs_out_under_its_limit_is_never_a_refusal() {
    let Some(tree) = real_tree() else { return };
    let tar = tree.to_tar();
    let need = bundle_memory_need(tar.len() as u64, 1);
    for step in 0..12u64 {
        let free = need + 1 + step * (24 << 20);
        match runner()
            .with_free_memory(free)
            .bundle_of(&tar, 1, BUNDLE_DEADLINE)
        {
            Ok(_) | Err(BundleError::Memory { started: true, .. }) => {}
            other => panic!("with {free} free: {:?}", other.map(drop)),
        }
    }
}

/// A build whose whole input is bounded is not limited: PiDroid's own code builds whatever is
/// free.
#[test]
fn a_bounded_build_is_neither_limited_nor_refused() {
    let tar = tiny_tree("export const x = 1;\n").to_tar();
    let none_free = runner().with_free_memory(1);
    none_free.bundle(&tar, PATIENT).expect("built");
    let dir = tempfile::tempdir().unwrap();
    to_file(&none_free, tar, &DiskSpace::default(), dir.path()).expect("built");
}

#[test]
fn an_input_over_the_cap_is_limited_without_packages_too() {
    let dir = tempfile::tempdir().unwrap();
    let tar = vec![0; BUNDLE_MAX_INPUT + 1];
    let small = runner().with_free_memory(1);
    let got = to_file(&small, tar, &DiskSpace::default(), dir.path());
    memory_of(got.map(drop));
}

/// A stand-in converter that runs `body`.
#[cfg(unix)]
fn scripted(dir: &std::path::Path, body: &str) -> ChildRunner {
    use std::os::unix::fs::PermissionsExt;
    let exe = dir.join("converter.sh");
    std::fs::write(&exe, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    ChildRunner::new(exe).with_free_memory(1 << 30)
}

/// A byte now and then, for a few seconds: never silent for long, never done.
#[cfg(unix)]
const DRIP: &str = "i=0; while [ $i -lt 80 ]; do printf x; /bin/sleep 0.1; i=$((i+1)); done";

#[cfg(unix)]
#[test]
fn a_limited_bundle_ends_at_its_deadline_though_the_converter_drips() {
    let dir = tempfile::tempdir().unwrap();
    let started = std::time::Instant::now();
    let got = scripted(dir.path(), DRIP).bundle_of(b"tar", 1, Duration::from_secs(1));
    assert_eq!(
        got.map(drop),
        Err(BundleError::Unavailable("timed out".into()))
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A build waits for the one before it no longer than its own time.
#[cfg(unix)]
#[test]
fn a_build_that_cannot_take_its_turn_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let runner = scripted(dir.path(), "printf . > \"$0.started\"; exec /bin/sleep 6");
    let holder = runner.clone();
    let held = std::thread::spawn(move || holder.bundle_of(b"tar", 1, PATIENT).map(drop));
    while !dir.path().join("converter.sh.started").exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
    let busy = Err(BundleError::Unavailable(pidroid_core::convert::BUSY.into()));
    let started = std::time::Instant::now();
    let got = runner.bundle_of(b"tar", 1, Duration::from_millis(300));
    assert_eq!(got.map(drop), busy);
    let size = BundleInput {
        bytes: 3,
        set_bytes: 1,
    };
    let got = runner.bundle_to_file(
        Box::new(Cursor::new(b"tar".to_vec())),
        size,
        &dir.path().join("out"),
        &DiskSpace::default(),
        Duration::from_millis(300),
        None,
    );
    assert_eq!(got.map(drop), busy);
    assert!(started.elapsed() < Duration::from_secs(4));
    let _ = held.join();
}

#[cfg(unix)]
#[test]
fn a_bundle_to_a_file_ends_when_told_to_stop() {
    let dir = tempfile::tempdir().unwrap();
    let runner = scripted(dir.path(), "cat >/dev/null; exec /bin/sleep 60");
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        flag.store(true, Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    let to = dir.path().join("out");
    let got = runner.bundle_to_file(
        Box::new(Cursor::new(b"tar".to_vec())),
        BundleInput {
            bytes: 3,
            set_bytes: 1,
        },
        &to,
        &DiskSpace::default(),
        PATIENT,
        Some(&stop),
    );
    stopper.join().unwrap();
    assert_eq!(got.map(drop), Err(BundleError::Stopped));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(!to.exists());
}

/// A converter that cannot be asked what is free has not said that nothing is.
struct Unreadable;

impl Converter for Unreadable {
    fn run(&self, _: Op, _: &[u8], _: usize, _: Duration) -> Result<Vec<u8>, ConvertError> {
        unreachable!("nothing is started")
    }

    fn free_memory(&self) -> Result<Option<u64>, String> {
        Err("no answer".into())
    }
}

#[test]
fn free_memory_that_cannot_be_read_is_not_none_free() {
    let got = Unreadable.bundle_of(b"tar", 1, PATIENT).map(drop);
    assert!(
        matches!(&got, Err(BundleError::Unavailable(m)) if m.contains("no answer")),
        "{got:?}"
    );
    let dir = tempfile::tempdir().unwrap();
    let size = BundleInput {
        bytes: 3,
        set_bytes: 1,
    };
    let got = Unreadable.bundle_to_file(
        Box::new(Cursor::new(b"tar".to_vec())),
        size,
        &dir.path().join("out"),
        &DiskSpace::default(),
        PATIENT,
        None,
    );
    assert!(
        matches!(&got, Err(BundleError::Unavailable(m)) if m.contains("no answer")),
        "{got:?}"
    );
}

/// Gives nothing but an error.
struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the disk went away"))
    }
}

#[test]
fn a_build_of_input_not_read_whole_is_no_build() {
    let dir = tempfile::tempdir().unwrap();
    let disk = DiskSpace::default();
    let tar = tiny_tree("export const x = 1;\n").to_tar();
    // Everything arrives, and then reading fails: what was built may be of a cut input.
    let failing = Box::new(Cursor::new(tar.clone()).chain(Broken));
    let size = BundleInput {
        bytes: tar.len() as u64,
        set_bytes: 0,
    };
    let got = to_file_from(&runner(), failing, size, &disk, dir.path()).map(drop);
    assert!(
        matches!(&got, Err(BundleError::Unavailable(m)) if m.contains("the disk went away")),
        "{got:?}"
    );
    // Fewer bytes than the tar has.
    let size = BundleInput {
        bytes: tar.len() as u64 + 512,
        set_bytes: 0,
    };
    let got = to_file_from(
        &runner(),
        Box::new(Cursor::new(tar)),
        size,
        &disk,
        dir.path(),
    )
    .map(drop);
    assert!(
        matches!(&got, Err(BundleError::Unavailable(m)) if m.contains("whole")),
        "{got:?}"
    );
}

/// A converter that could not set itself up ran nothing: not the tree's fault, and not a lack
/// of memory.
#[cfg(unix)]
#[test]
fn a_converter_that_did_not_run_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let said = dir.path().join("said");
    let wire = pidroid_convert_wire::encode_not_run("cannot limit VmData");
    std::fs::write(&said, wire).unwrap();
    let runner = scripted(
        dir.path(),
        &format!("cat >/dev/null; cat {}", said.display()),
    );
    let why = |got: Result<(), BundleError>| match got {
        Err(BundleError::Unavailable(why)) => why,
        other => panic!("{other:?}"),
    };
    let held = why(runner.bundle_of(b"tar", 1, PATIENT).map(drop));
    assert_eq!(held, "cannot limit VmData");
    let size = BundleInput {
        bytes: 3,
        set_bytes: 1,
    };
    let got = runner.bundle_to_file(
        Box::new(Cursor::new(b"tar".to_vec())),
        size,
        &dir.path().join("out"),
        &DiskSpace::default(),
        PATIENT,
        None,
    );
    assert_eq!(why(got.map(drop)), "cannot limit VmData");
}
