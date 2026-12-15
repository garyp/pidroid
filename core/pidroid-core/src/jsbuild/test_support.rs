//! Test-only: the base build of `runtime-js` and its bytecode, memoized once per test process (spec
//! call 3: Rust tests share one cached build per run). Never in a release: it needs Rolldown
//! (`convert-child`, which the dev-dependency on this package turns on) and the engine
//! (`test-hooks`). `pidroid-runtime`'s `tests/compile.rs` holds a small copy of the same memo, since
//! that crate cannot depend on this one.
//!
//! The tests skip with a message when the tree cannot be read (no `node_modules`); a build error fails them. Unless
//! `PIDROID_REQUIRE_REAL_TREE=1` (scripts/test.sh), when they panic instead.

use std::path::Path;
use std::sync::OnceLock;

use pidroid_bundle::{build_agent, build_agent_module, BuildOutput, Tree};

/// The reason a build is skipped: there is no tree to build. Any other build error fails the test.
const NO_TREE: &str = "runtime-js/node_modules is absent (run `npm ci` there)";

/// Skips on [`NO_TREE`] and panics on any other error, so a build that breaks is not mistaken for a missing tree.
fn skip_or_fail(reason: &str) {
    assert!(reason == NO_TREE, "the build failed: {reason}");
    skip(reason);
}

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
                return Err(NO_TREE.to_string());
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
            skip_or_fail(e);
            None
        }
    }
}

/// One module built from `source` (TypeScript at the root of `runtime-js`, so `"./src/x.ts"` in it is `src/x.ts`) as
/// the agent is built: Node shims, `pidroid:*` modules, one file. `None` after a skip message. Runs on a plain
/// thread, like [`base_build`].
pub fn bundle_module(source: &str) -> Option<String> {
    let source = source.to_string();
    let built = std::thread::spawn(move || {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js");
        if !root.join("node_modules").is_dir() {
            return Err(NO_TREE.to_string());
        }
        let mut tree = Tree::from_dir(&root, None).map_err(|e| e.to_string())?;
        tree.files
            .insert("probe-entry.ts".into(), source.into_bytes());
        let js =
            build_agent_module(&tree, "probe-entry.ts", false, true).map_err(|e| e.to_string())?;
        String::from_utf8(js).map_err(|e| e.to_string())
    })
    .join()
    .unwrap_or_else(|_| Err("the build panicked".into()));
    match built {
        Ok(js) => Some(js),
        Err(e) => {
            skip_or_fail(&e);
            None
        }
    }
}

/// The tree the phone holds as its base (`runtime-js/dist/base`: `src`, the `node_modules` closure and the config,
/// written by `npm run build`), memoized, or `None` after a skip message. The candidate tests send it, edited, to the
/// real converter.
pub fn dist_base_tree() -> Option<&'static Tree> {
    static TREE: OnceLock<Result<Tree, String>> = OnceLock::new();
    let tree = TREE.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/base");
        if !root.join("src").is_dir() {
            return Err(
                "runtime-js/dist/base is not built (run `npm run build` there)".to_string(),
            );
        }
        Tree::from_dir(&root, None).map_err(|e| e.to_string())
    });
    match tree {
        Ok(t) => Some(t),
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

/// The base's bytecode as the [`BundleCode`] the sandbox and in-process runtimes load, memoized
/// (so the bytes are leaked once per test process, however many runtimes boot from them).
pub fn base_code() -> Option<&'static std::sync::Arc<pidroid_runtime::runtime::BundleCode>> {
    static CODE: OnceLock<std::sync::Arc<pidroid_runtime::runtime::BundleCode>> = OnceLock::new();
    if let Some(done) = CODE.get() {
        return Some(done);
    }
    let compiled = base_bytecode()?;
    Some(CODE.get_or_init(|| {
        let mut modules = compiled.iter().cloned();
        let (_, entry) = modules.next().expect("the entry's bytecode");
        std::sync::Arc::new(pidroid_runtime::runtime::BundleCode::new(
            entry,
            modules.collect(),
        ))
    }))
}

/// A [`BundleCompiler`](super::BundleCompiler) that compiles in this process with the engine
/// (`test-hooks`), and remembers each result by the sources' hash: tests that boot the agent many
/// times compile the base once per process.
pub struct MemoCompiler;

#[async_trait::async_trait]
impl super::BundleCompiler for MemoCompiler {
    async fn compile(
        &self,
        entry: &str,
        chunks: &[(String, String)],
    ) -> Result<Vec<(String, Vec<u8>)>, super::CompileError> {
        use sha2::{Digest, Sha256};
        use std::collections::HashMap;
        use std::sync::Mutex;
        static MEMO: OnceLock<Mutex<HashMap<[u8; 32], Vec<(String, Vec<u8>)>>>> = OnceLock::new();
        let mut h = Sha256::new();
        for (n, s) in std::iter::once(("agent", entry))
            .chain(chunks.iter().map(|(n, s)| (n.as_str(), s.as_str())))
        {
            h.update((n.len() as u64).to_le_bytes());
            h.update(n.as_bytes());
            h.update((s.len() as u64).to_le_bytes());
            h.update(s.as_bytes());
        }
        let key: [u8; 32] = h.finalize().into();
        let memo = MEMO.get_or_init(Default::default);
        if let Some(done) = memo.lock().unwrap().get(&key) {
            return Ok(done.clone());
        }
        let (entry, chunks) = (entry.to_string(), chunks.to_vec());
        let done = tokio::task::spawn_blocking(move || {
            pidroid_runtime::runtime::compile_modules(&entry, &chunks)
        })
        .await
        .map_err(|e| super::CompileError::Unavailable(e.to_string()))?
        .map_err(super::CompileError::Rejected)?;
        memo.lock().unwrap().insert(key, done.clone());
        Ok(done)
    }

    async fn describe(
        &self,
        entry: &[u8],
        chunks: &[(String, Vec<u8>)],
    ) -> Result<String, super::CompileError> {
        // In this process, with the engine; the same loading as the phone's child compiler.
        super::RuntimeCompiler {
            factory: std::sync::Arc::new(pidroid_runtime::runtime::QuickJsFactory),
            limits: pidroid_runtime::runtime::RuntimeLimits::default(),
        }
        .describe(entry, chunks)
        .await
    }
}

/// What the base build derives (registry, import map, tool views, skills): its own `describeDerived()` answered in
/// this process and the real tree's static facts, as the pipeline computes them. Memoized. `None` after a skip
/// message (no `node_modules`).
pub fn base_derived() -> Option<std::sync::Arc<super::Derived>> {
    static DERIVED: OnceLock<Result<std::sync::Arc<super::Derived>, String>> = OnceLock::new();
    let made = DERIVED.get_or_init(|| {
        let compiled =
            base_bytecode().ok_or_else(|| "the base cannot be built here".to_string())?;
        let (entry, chunks) = {
            let mut modules = compiled.iter().cloned();
            let (_, entry) = modules.next().ok_or("the entry's bytecode")?;
            (entry, modules.collect::<Vec<_>>())
        };
        // The runtime blocks on its own threads, so it answers from a plain thread with a runtime of its own.
        std::thread::spawn(move || {
            let tokio = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            let text = tokio
                .block_on(async {
                    use super::BundleCompiler;
                    MemoCompiler.describe(&entry, &chunks).await
                })
                .map_err(|e| format!("{e:?}"))?;
            let js: super::JsDerived = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js");
            let tree = Tree::from_dir(&root, None).map_err(|e| e.to_string())?;
            let stat = pidroid_bundle::derive_static(&tree).map_err(|e| e.to_string())?;
            super::Derived::compute(js, stat)
                .map(std::sync::Arc::new)
                .map_err(|e| format!("{e:?}"))
        })
        .join()
        .unwrap_or_else(|_| Err("describing the base panicked".into()))
    });
    match made {
        Ok(d) => Some(d.clone()),
        Err(e) => {
            skip(e);
            None
        }
    }
}

/// A [`Converter`](crate::convert::Converter) that answers a bundle with the memoized base build
/// whatever tree it is sent, and counts the asks. The tests that boot the agent use it so they
/// build the base once per process; `tests/` that exercise the real converter use
/// [`ChildRunner`](crate::convert::ChildRunner).
pub struct BaseConverter {
    pub calls: std::sync::atomic::AtomicUsize,
    /// How many of the next asks fail as `Unavailable` (a converter that could not answer).
    pub fail_first: std::sync::atomic::AtomicUsize,
}

impl BaseConverter {
    pub fn new() -> Self {
        Self {
            calls: std::sync::atomic::AtomicUsize::new(0),
            fail_first: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// A converter whose first `n` asks fail as `Unavailable`.
    pub fn failing_first(n: usize) -> Self {
        let c = Self::new();
        c.fail_first.store(n, std::sync::atomic::Ordering::SeqCst);
        c
    }
}

impl Default for BaseConverter {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::convert::Converter for BaseConverter {
    fn run(
        &self,
        op: pidroid_convert_wire::Op,
        _: &[u8],
        _: usize,
        _: std::time::Duration,
    ) -> Result<Vec<u8>, crate::convert::ConvertError> {
        Err(crate::convert::ConvertError::Failed(format!(
            "BaseConverter answers bundles only, not {op:?}"
        )))
    }

    fn bundle(
        &self,
        _: &[u8],
        _: std::time::Duration,
    ) -> Result<BuildOutput, crate::convert::BundleError> {
        use std::sync::atomic::Ordering::SeqCst;
        self.calls.fetch_add(1, SeqCst);
        if self
            .fail_first
            .fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(crate::convert::BundleError::Unavailable("timed out".into()));
        }
        base_build().cloned().ok_or_else(|| {
            crate::convert::BundleError::Unavailable("the base tree cannot be built here".into())
        })
    }
}
