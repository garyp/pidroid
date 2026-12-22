//! The HTML converter's runner (plan 1d Task 8b): `ChildRunner` runs `pidroid-convert` in a
//! child process with HTML on stdin, kills it at the deadline and caps its address space, so a
//! hostile page costs a bounded time and never this process's memory.

use crate::html_cases;

use std::time::{Duration, Instant};

use html_cases::{article, attr_flood, hostile};

use pidroid_core::convert::{ChildRunner, ConvertError, CHILD_MEMORY_BYTES};
use pidroid_core::html_text::{convert, CONVERT_TIMEOUT};

const MIB: usize = 1024 * 1024;

fn runner() -> ChildRunner {
    ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert"))
}

#[test]
fn ordinary_page_converts() {
    let t = convert(
        &runner(),
        b"<h1>Hi</h1><ul><li>a<li>b</ul><script>x()</script>",
        1000,
        CONVERT_TIMEOUT,
    )
    .unwrap();
    assert_eq!(t.text, "# Hi\n* a\n* b");
    assert!(!t.cut);
}

/// An ordinary 4 MiB page converts well within the deadline; the text is cut at `max_out`, at a
/// character boundary.
#[test]
fn big_page_converts_and_output_is_capped() {
    let html = article(4 * MIB);
    let started = Instant::now();
    let t = convert(&runner(), html.as_bytes(), 64 * 1024, CONVERT_TIMEOUT).unwrap();
    let took = started.elapsed();
    assert!(t.cut);
    assert!(
        t.text.len() <= 64 * 1024 && t.text.len() > 63 * 1024,
        "{}",
        t.text.len()
    );
    assert!(
        t.text.starts_with("# The Danube & the Rhine\n"),
        "{:?}",
        &t.text[..100]
    );
    assert!(!t.text.contains("not text"));
    assert!(took < CONVERT_TIMEOUT / 2, "took {took:?}");
    // Multi-byte text cut at a boundary.
    let t = convert(&runner(), "<p>ééé".as_bytes(), 3, CONVERT_TIMEOUT).unwrap();
    assert_eq!((t.text.as_str(), t.cut), ("é", true));
}

/// Each hostile 4 MiB page ends in `Timeout` or `Crashed` (out of memory under the address space
/// cap) within the deadline plus a second.
#[test]
fn hostile_pages_killed() {
    for (name, html) in hostile(4 * MIB) {
        let started = Instant::now();
        let res = convert(&runner(), html.as_bytes(), 64 * 1024, CONVERT_TIMEOUT);
        let took = started.elapsed();
        eprintln!(
            "{name}: {res:?} after {took:?}",
            res = res.as_ref().map(|t| t.text.len())
        );
        assert!(
            matches!(res, Err(ConvertError::Timeout | ConvertError::Crashed(_))),
            "{name}: {:?}",
            res.map(|t| t.text.len())
        );
        assert!(
            took < CONVERT_TIMEOUT + Duration::from_secs(1),
            "{name} took {took:?}"
        );
    }
}

/// The address space cap: a page that needs more than the cap crashes the child (Rust aborts on
/// a failed allocation), not this process.
#[test]
fn memory_cap_crashes_the_child() {
    assert_eq!(CHILD_MEMORY_BYTES, 512 << 20);
    let html = article(4 * MIB);
    let res = convert(
        &runner().with_memory(64 << 20),
        html.as_bytes(),
        1024,
        CONVERT_TIMEOUT,
    );
    assert!(matches!(res, Err(ConvertError::Crashed(_))), "{res:?}");
}

#[test]
fn short_deadline_times_out() {
    let started = Instant::now();
    let res = convert(
        &runner(),
        attr_flood(MIB).as_bytes(),
        1024,
        Duration::from_millis(200),
    );
    assert_eq!(res, Err(ConvertError::Timeout));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn missing_converter_fails() {
    let res = convert(
        &ChildRunner::new("/nonexistent/pidroid-convert"),
        b"<p>x",
        10,
        CONVERT_TIMEOUT,
    );
    assert!(
        matches!(&res, Err(ConvertError::Failed(e)) if e.contains("cannot start")),
        "{res:?}"
    );
}

/// The default runner finds the binary next to the test executable's directory
/// (`target/<profile>/deps/..`), as the CLI finds it next to its own.
#[test]
fn default_runner_finds_the_binary() {
    let r = ChildRunner::beside_current_exe();
    assert_eq!(
        r.exe().canonicalize().unwrap(),
        std::path::Path::new(env!("CARGO_BIN_EXE_pidroid-convert"))
            .canonicalize()
            .unwrap()
    );
}

/// A converter that exits 0 without the status byte (killed or crashed part way through its
/// output, as far as the stream shows) is `Crashed`, never text; one that writes it is text.
#[test]
fn output_without_status_byte_is_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, body: &str| {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.path().join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        ChildRunner::new(p)
    };
    let res = convert(
        &script("partial", "cat >/dev/null; printf abc"),
        b"<p>x",
        10,
        CONVERT_TIMEOUT,
    );
    assert!(matches!(res, Err(ConvertError::Crashed(_))), "{res:?}");
    let res = convert(
        &script("empty", "cat >/dev/null"),
        b"<p>x",
        10,
        CONVERT_TIMEOUT,
    );
    assert!(matches!(res, Err(ConvertError::Crashed(_))), "{res:?}");
    let res = convert(
        &script("whole", r"cat >/dev/null; printf 'abc\376'"),
        b"<p>x",
        10,
        CONVERT_TIMEOUT,
    );
    assert_eq!(res.unwrap().text, "abc");
}

/// The default runner's path is absolute: never a bare name looked up on `PATH`.
#[test]
fn default_runner_path_is_absolute() {
    assert!(ChildRunner::beside_current_exe().exe().is_absolute());
}

/// A converter that was busy with an earlier call until the deadline (Android's queue).
struct Busy;

impl pidroid_core::convert::Converter for Busy {
    fn run(
        &self,
        _: pidroid_core::convert::Op,
        _: &[u8],
        _: usize,
        _: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        Err(ConvertError::Busy)
    }
}

/// Waiting for the converter is not "too complex": the page and the image get the busy message.
#[test]
fn queue_wait_is_busy_not_too_complex() {
    use pidroid_core::convert::BUSY;
    let e = convert(&Busy, b"<p>x</p>", 100, CONVERT_TIMEOUT).unwrap_err();
    assert_eq!(pidroid_core::html_text::message(&e), BUSY);
    let limits = pidroid_core::convert::ImageLimits {
        max_width: 2000,
        max_height: 2000,
        max_bytes: 4_718_592,
    };
    let v = pidroid_core::images::prepare(&Busy, b"\x89PNG", limits);
    assert_eq!(v["error"], BUSY, "{v}");
}
