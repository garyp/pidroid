//! The bundling memory probe ([`pidroid_core::convert_probe`]) through the real child process.

use pidroid_bundle::Tree;
use pidroid_core::convert::ChildRunner;
use pidroid_core::convert_probe::{bundle_probe, write_probe_tar, Mode, ProbeReport};

const CHILD: &str = env!("CARGO_BIN_EXE_pidroid-convert");

fn base_tree() -> Option<Tree> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/base");
    if !root.join("src").is_dir() {
        assert_ne!(
            std::env::var("PIDROID_REQUIRE_REAL_TREE").as_deref(),
            Ok("1"),
            "runtime-js/dist/base is not built (npm run build)"
        );
        eprintln!("SKIPPED: runtime-js is not built");
        return None;
    }
    Some(Tree::from_dir(&root, None).expect("reads the base tree"))
}

fn probe(base: &Tree, megabytes: usize, files: usize, mode: Mode) -> ProbeReport {
    let dir = tempfile::tempdir().unwrap();
    let tar = dir.path().join("probe.tar");
    write_probe_tar(base, megabytes, files, &tar).expect("writes the tar");
    bundle_probe(&ChildRunner::new(CHILD), &tar, dir.path(), mode)
}

#[test]
fn the_probe_bundles_every_added_module() {
    let Some(base) = base_tree() else { return };
    let plain = probe(&base, 0, 0, Mode::Stream);
    assert!(plain.ok, "{plain:?}");
    // Many small files, and one file far over the transpiler's 512 KiB: a package's JavaScript
    // never goes through the transpiler.
    for files in [10, 1] {
        let grown = probe(&base, 1, files, Mode::Stream);
        assert!(grown.ok, "{files} files: {grown:?}");
        // Nothing is shaken away, and the modules go into the chunks there already are.
        assert!(
            grown.out_bytes > plain.out_bytes + (1 << 19),
            "{files} files: {grown:?} {plain:?}"
        );
        assert_eq!(grown.outputs, plain.outputs, "{grown:?}");
        assert!(grown.input_bytes > plain.input_bytes + (1 << 20));
    }
}

#[test]
fn the_probe_measures_a_whole_bundle_alike() {
    let Some(base) = base_tree() else { return };
    let stream = probe(&base, 1, 4, Mode::Stream);
    let whole = probe(&base, 1, 4, Mode::Whole);
    assert!(whole.ok && stream.ok, "{whole:?} {stream:?}");
    assert_eq!(
        (whole.out_bytes, whole.outputs),
        (stream.out_bytes, stream.outputs)
    );
    assert!(whole.rss_peak_kb >= whole.rss_before_kb && whole.rss_before_kb > 0);
}

/// The self-tests take a reply with an `error` key to be a failed op, so a report has none.
#[test]
fn a_report_is_not_an_error_reply() {
    let Some(base) = base_tree() else { return };
    let report = serde_json::to_value(probe(&base, 0, 0, Mode::Stream)).unwrap();
    assert!(report.get("error").is_none(), "{report}");
}

#[test]
fn a_converter_that_dies_is_reported_as_such() {
    let Some(base) = base_tree() else { return };
    let dir = tempfile::tempdir().unwrap();
    let tar = dir.path().join("probe.tar");
    write_probe_tar(&base, 0, 0, &tar).expect("writes the tar");
    for mode in [Mode::Stream, Mode::Whole] {
        let runner = ChildRunner::new(CHILD).with_memory(512 << 20);
        let got = bundle_probe(&runner, &tar, dir.path(), mode);
        assert!(!got.ok, "{got:?}");
        assert!(
            got.failure
                .as_deref()
                .is_some_and(|e| e.starts_with("crashed")),
            "{got:?}"
        );
    }
}
