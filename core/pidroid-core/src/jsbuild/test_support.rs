//! Test-only: the base build of `runtime-js` and its bytecode, memoized once per test process (spec
//! call 3: Rust tests share one cached build per run). Never in a release: it needs Rolldown
//! (`convert-child`, which the dev-dependency on this package turns on) and the engine
//! (`test-hooks`). `pidroid-runtime`'s `tests/compile.rs` holds a small copy of the same memo, since
//! that crate cannot depend on this one.
//!
//! The tests skip with a message when the tree cannot be read (no `node_modules`), unless
//! `PIDROID_REQUIRE_REAL_TREE=1` (scripts/test.sh), when they panic instead.

use std::path::Path;
use std::sync::OnceLock;

use pidroid_bundle::{build_agent, BuildOutput, Tree};

/// `PIDROID_REQUIRE_REAL_TREE=1` makes a skip a failure.
fn skip(reason: &str) {
    if std::env::var("PIDROID_REQUIRE_REAL_TREE").as_deref() == Ok("1") {
        panic!("PIDROID_REQUIRE_REAL_TREE=1 and the test would be skipped: {reason}");
    }
    eprintln!("SKIPPED: {reason}");
}

/// The base build of `runtime-js` (entry and chunks as source), or `None` after a skip message.
/// `build_agent` blocks on a runtime of its own, so it runs on a plain thread, never inside a
/// test's Tokio runtime.
pub fn base_build() -> Option<&'static BuildOutput> {
    static BUILD: OnceLock<Result<BuildOutput, String>> = OnceLock::new();
    let built = BUILD.get_or_init(|| {
        std::thread::spawn(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js");
            if !root.join("node_modules").is_dir() {
                return Err("runtime-js/node_modules is absent (run `npm ci` there)".to_string());
            }
            let tree = Tree::from_dir(&root, None).map_err(|e| e.to_string())?;
            build_agent(&tree).map_err(|e| e.to_string())
        })
        .join()
        .unwrap_or_else(|_| Err("the build panicked".into()))
    });
    match built {
        Ok(out) => Some(out),
        Err(e) => {
            skip(e);
            None
        }
    }
}

/// The base's sources as `AgentRuntime::compile_bundle` takes them: the entry and the
/// `(name, source)` chunks.
pub fn base_sources() -> Option<(String, Vec<(String, String)>)> {
    let out = base_build()?;
    let text = |b: &[u8]| String::from_utf8(b.to_vec()).expect("a build output is UTF-8");
    Some((
        text(&out.entry_source),
        out.chunks
            .iter()
            .map(|(n, b)| (n.clone(), text(b)))
            .collect(),
    ))
}

/// The base compiled to QuickJS bytecode by this process's own engine (`agent` first, then the
/// chunks in manifest order), memoized.
pub fn base_bytecode() -> Option<&'static [(String, Vec<u8>)]> {
    static BYTECODE: OnceLock<Vec<(String, Vec<u8>)>> = OnceLock::new();
    if let Some(done) = BYTECODE.get() {
        return Some(done);
    }
    let (entry, chunks) = base_sources()?;
    Some(BYTECODE.get_or_init(|| {
        pidroid_runtime::runtime::compile_modules(&entry, &chunks).expect("the base compiles")
    }))
}
