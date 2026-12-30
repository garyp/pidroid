//! The one loading path: the tree, then the converter's Rolldown build
//! ([`Converter::bundle`]), then the runtime child's compile ([`BundleCompiler`]), then the
//! bytecode cache ([`BytecodeCache`], keyed by the tree's hash), then boot.
//!
//! [`load_effective`] answers from the cache when the tree's key is there and builds, compiles
//! and caches otherwise. Every start goes through it: there is no precompiled bundle in the
//! app and no fallback when this fails (the agent then reports the failure, and the UI offers a
//! retry for the failures a retry can fix, [`PipelineError::retryable`]).

use std::sync::Arc;

use pidroid_bundle::{tree_hash, Tree};
use pidroid_runtime::runtime::{
    AgentChunks, BundleCode, HostTable, Message, ModuleSource, NoModules, RuntimeError,
    RuntimeFactory, RuntimeLimits, Trust, AGENT_MODULE,
};

use super::cache::{BytecodeCache, CacheKey, CachedBuild};
use super::derived::{Derived, DerivedError, JsDerived};
use crate::convert::{BundleError, Converter};

/// Where a load is. Reported in order, each at most once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Hashing the tree and looking in the cache.
    Checking,
    /// Checking the user's own changes against an updated base ([`super::reconcile`]).
    CheckingEdits,
    /// Rolldown, in the converter.
    Bundling,
    /// QuickJS, in a runtime child.
    Compiling,
}

impl Phase {
    /// The word the progress screen shows after "Preparing PiDroid for this phone: ".
    pub fn text(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::CheckingEdits => "checking your edits",
            Self::Bundling => "bundling",
            Self::Compiling => "compiling",
        }
    }
}

/// Why a load failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PipelineError {
    /// The tree does not build. The text is the build's own, written for whoever edited the tree.
    /// Asking again gives the same answer.
    Build(String),
    /// The runtime child could not compile what the build produced.
    Compile(String),
    /// The converter died (a signal, running out of memory). Retryable.
    ConverterKilled,
    /// The build does not fit in the memory that is free ([`BundleError::Memory`], in its words;
    /// `started` as there). Retryable.
    Memory { why: String, started: bool },
    /// The converter gave no answer this time (a timeout, busy, could not start). Retryable.
    Unavailable(String),
    /// The cache or the tree could not be read. Retryable.
    Disk(String),
    /// The installed base is not what the APK unpacked. Asking again gives the same answer.
    Damaged(String),
}

impl PipelineError {
    /// Whether asking again can succeed without the tree changing.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            Self::ConverterKilled | Self::Memory { .. } | Self::Unavailable(_) | Self::Disk(_)
        )
    }

    /// Whether the build was refused before it started, for want of memory: nothing was tried.
    pub fn refused_for_memory(&self) -> bool {
        matches!(self, Self::Memory { started: false, .. })
    }
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Build(m) => write!(f, "PiDroid's JavaScript does not build: {m}"),
            Self::Compile(m) => write!(f, "PiDroid's JavaScript did not compile: {m}"),
            Self::ConverterKilled => f.write_str(
                "Preparing PiDroid was stopped (the build ran out of memory or crashed). Try again.",
            ),
            Self::Memory { why, .. } => write!(
                f,
                "Preparing PiDroid needs more memory: {why}. Close other apps and try again."
            ),
            Self::Unavailable(m) => write!(f, "Preparing PiDroid did not run: {m}. Try again."),
            Self::Disk(m) => write!(f, "PiDroid could not read its code ({m}). Try again."),
            Self::Damaged(m) => f.write_str(m),
        }
    }
}

impl From<BundleError> for PipelineError {
    fn from(e: BundleError) -> Self {
        match e {
            BundleError::Refused(m) => Self::Build(m),
            BundleError::Unavailable(m) => Self::Unavailable(m),
            BundleError::Killed => Self::ConverterKilled,
            e @ BundleError::Stopped => Self::Unavailable(e.to_string()),
            e @ BundleError::Memory { started, .. } => Self::Memory {
                why: e.to_string(),
                started,
            },
        }
    }
}

/// Why a [`BundleCompiler`] gave no bytecode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// The compiler read the sources and refused them (a syntax error, a limit): the same
    /// sources give the same answer.
    Rejected(String),
    /// The compile did not run to an answer: the child did not start, died (the low-memory
    /// killer) or passed its wall. The same sources may compile when asked again.
    Unavailable(String),
}

/// What a runtime's error means for a compile: only the JavaScript engine's own error is the
/// sources' fault. A child that did not start (a `Js` error that says so), a dead or silent one
/// ([`RuntimeError::Poisoned`]) and a spent budget are not.
pub fn compile_error(e: RuntimeError) -> CompileError {
    match e {
        RuntimeError::Js(m) if m.starts_with(crate::runtime_child::NO_CHILD) => {
            CompileError::Unavailable(m)
        }
        RuntimeError::Js(m) => CompileError::Rejected(m),
        other => CompileError::Unavailable(other.to_string()),
    }
}

/// What a runtime's error means for describing a build: the describe loads the build's entry, which runs the edited
/// code's top level, and the budgets are fixed counts, so a spent budget is that code's fault and asking again gives the
/// same answer (a loop at load time must not read as "try again": the boot watchdog counts only code faults). The rest is
/// as for a compile.
fn describe_error(e: RuntimeError) -> CompileError {
    match e {
        RuntimeError::CpuBudgetExceeded | RuntimeError::HeapExhausted => {
            CompileError::Rejected(format!("loading it spent too much time or memory ({e})"))
        }
        e => compile_error(e),
    }
}

/// Compiles the build's sources to QuickJS bytecode, in a process that is not the core.
#[async_trait::async_trait]
pub trait BundleCompiler: Send + Sync {
    /// `entry` as module `agent`, each of `chunks` (name, source) under its name; the result is
    /// `agent` first, then the chunks in order.
    async fn compile(
        &self,
        entry: &str,
        chunks: &[(String, String)],
    ) -> Result<Vec<(String, Vec<u8>)>, CompileError>;

    /// What the compiled build says of itself: loads `entry` (module `agent`) and `chunks` (as
    /// [`BundleCompiler::compile`] returned them) in a runtime with no host functions and returns
    /// the JSON text `describeDerived()` answers ([`JsDerived`]). The function is pure, so any
    /// runtime can answer, and the runtime is stopped afterwards.
    async fn describe(
        &self,
        entry: &[u8],
        chunks: &[(String, Vec<u8>)],
    ) -> Result<String, CompileError>;
}

/// The longest `describeDerived` may take, loading the bundle included.
const DESCRIBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// A [`BundleCompiler`] that starts one runtime of `factory` (a child process, on a phone), asks
/// it to compile, and stops it: the compile's buffers are freed with the child, and the runtime
/// that then boots is a fresh one.
pub struct RuntimeCompiler {
    pub factory: Arc<dyn RuntimeFactory>,
    pub limits: RuntimeLimits,
}

#[async_trait::async_trait]
impl BundleCompiler for RuntimeCompiler {
    async fn compile(
        &self,
        entry: &str,
        chunks: &[(String, String)],
    ) -> Result<Vec<(String, Vec<u8>)>, CompileError> {
        let (factory, limits) = (self.factory.clone(), self.limits);
        let rt = tokio::task::spawn_blocking(move || {
            factory.spawn(limits, HostTable::new(), Arc::new(NoModules))
        })
        .await
        .map_err(|e| CompileError::Unavailable(format!("starting the compiler failed: {e}")))?
        .map_err(compile_error)?;
        let out = rt.compile_bundle(entry, chunks).await;
        rt.shutdown().await;
        out.map_err(compile_error)
    }

    async fn describe(
        &self,
        entry: &[u8],
        chunks: &[(String, Vec<u8>)],
    ) -> Result<String, CompileError> {
        let names: Vec<String> = chunks.iter().map(|(n, _)| n.clone()).collect();
        let chunks_in_core = self.factory.chunks_in_core();
        let code = BundleCode::new(entry.to_vec(), chunks.to_vec());
        // As `agent.rs` boots the bundle: a runtime in this process reads the chunks' bytecode from the core's
        // source, one in a child process is sent the bytes and told only the names.
        #[cfg(feature = "in-process-runtime")]
        let modules: Arc<dyn ModuleSource> = Arc::new(if chunks_in_core {
            AgentChunks::with_bundle(NoModules, &code).map_err(compile_error)?
        } else {
            AgentChunks::new(NoModules, names)
        });
        #[cfg(not(feature = "in-process-runtime"))]
        let modules: Arc<dyn ModuleSource> = Arc::new(AgentChunks::new(NoModules, names));
        let (factory, limits) = (self.factory.clone(), self.limits);
        let rt =
            tokio::task::spawn_blocking(move || factory.spawn(limits, HostTable::new(), modules))
                .await
                .map_err(|e| {
                    CompileError::Unavailable(format!("starting the runtime failed: {e}"))
                })?
                .map_err(compile_error)?;
        let answer = tokio::time::timeout(DESCRIBE_TIMEOUT, async {
            if !chunks_in_core {
                // The chunks first (kept for the entry's imports), then the entry, which the runtime evaluates.
                for (name, bytes) in &code.chunks {
                    rt.load_bytecode(name, bytes.clone(), Trust::Bundled)
                        .await?;
                }
            }
            rt.load_bytecode(AGENT_MODULE, code.entry.clone(), Trust::Bundled)
                .await?;
            rt.call(AGENT_MODULE, "describeDerived", Message::json("[]"))
                .await
        })
        .await;
        rt.shutdown().await;
        match answer {
            Err(_) => Err(CompileError::Unavailable(
                "the build did not describe itself in time".into(),
            )),
            Ok(Err(e)) => Err(describe_error(e)),
            Ok(Ok(message)) => Ok(message.json),
        }
    }
}

/// Everything a load needs.
pub struct PipelineEnv {
    pub converter: Arc<dyn Converter>,
    pub compiler: Arc<dyn BundleCompiler>,
    pub cache: Arc<BytecodeCache>,
    /// [`pidroid_bundle::ROLLDOWN_VERSION`], in the key.
    pub rolldown: String,
    /// The pinned rquickjs version (`BaseManifest::quickjs`), in the key.
    pub quickjs: String,
    /// [`pidroid_runtime::bundle::INTERFACE_VERSION`], in the key.
    pub interface: u32,
}

impl PipelineEnv {
    /// The key of `tree`'s build.
    pub fn key(&self, tree: &Tree) -> CacheKey {
        self.key_of(tree_hash(tree))
    }

    /// The key of the build of the tree whose [`pidroid_bundle::tree_hash`] is `tree_hash`.
    pub fn key_of(&self, tree_hash: [u8; 32]) -> CacheKey {
        CacheKey {
            tree_hash,
            rolldown: self.rolldown.clone(),
            quickjs: self.quickjs.clone(),
            interface: self.interface,
        }
    }
}

/// A tree's bytecode, ready to load: the entry's (module `agent`) and each chunk's under the name
/// the build gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub entry: Vec<u8>,
    pub chunks: Vec<(String, Vec<u8>)>,
    pub key: CacheKey,
    /// What the build derived (the registry, import map, tool views, skills): from the cache entry on a hit, computed
    /// from the build's own `describeDerived()` and the tree on a miss.
    pub derived: Arc<Derived>,
    /// The build was read from the bytecode cache, not made now.
    pub from_cache: bool,
}

/// A chunk name as the build writes one: `chunks/<file>.mjs`, the file made of letters, digits,
/// `-`, `_` and `.`, and not starting with a dot.
pub fn plain_chunk_name(name: &str) -> bool {
    name.strip_prefix("chunks/").is_some_and(|file| {
        file.ends_with(".mjs")
            && !file.starts_with('.')
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    })
}

/// Builds `tree` with the converter's Rolldown and compiles the result in a runtime child: the entry's bytecode and each
/// chunk's, by the name the build gave it. Touches no cache: [`load_effective`] caches, and a candidate
/// ([`super::candidate`]) never does. `progress` is told [`Phase::Bundling`], then [`Phase::Compiling`].
pub async fn build_and_compile(
    converter: &Arc<dyn Converter>,
    compiler: &Arc<dyn BundleCompiler>,
    tree: &Tree,
    progress: impl Fn(Phase),
) -> Result<(Vec<u8>, Vec<(String, Vec<u8>)>), PipelineError> {
    progress(Phase::Bundling);
    let tar = tree.to_tar();
    let converter = converter.clone();
    let built = tokio::task::spawn_blocking(move || converter.bundle(&tar, super::BUNDLE_TIMEOUT))
        .await
        .map_err(|e| PipelineError::Unavailable(format!("the build task failed: {e}")))??;
    if let Some(bad) = built
        .chunks
        .iter()
        .map(|(n, _)| n)
        .find(|n| !plain_chunk_name(n))
    {
        return Err(PipelineError::Build(format!(
            "the build named a chunk {bad:?}, which is not a plain chunks/<file>.mjs path"
        )));
    }
    let text = |what: &str, bytes: &[u8]| {
        String::from_utf8(bytes.to_vec())
            .map_err(|_| PipelineError::Build(format!("{what} is not UTF-8")))
    };
    let entry = text("the entry", &built.entry_source)?;
    let chunks = built
        .chunks
        .iter()
        .map(|(n, b)| Ok((n.clone(), text(n, b)?)))
        .collect::<Result<Vec<_>, PipelineError>>()?;

    progress(Phase::Compiling);
    let mut compiled = compiler
        .compile(&entry, &chunks)
        .await
        .map_err(|e| match e {
            CompileError::Rejected(m) => PipelineError::Compile(m),
            CompileError::Unavailable(m) => {
                PipelineError::Unavailable(format!("the compile did not finish ({m})"))
            }
        })?;
    // The compile answers `agent` first, then the chunks as asked (the core checked that on the
    // way in; this keeps the pipeline honest about its own shape).
    let names_ok = compiled.len() == chunks.len() + 1
        && compiled[0].0 == pidroid_runtime::runtime::AGENT_MODULE
        && compiled[1..]
            .iter()
            .zip(&chunks)
            .all(|((got, _), (want, _))| got == want);
    if !names_ok {
        return Err(PipelineError::Compile(
            "the compiler returned other modules than it was given".into(),
        ));
    }
    let entry = compiled.remove(0).1;
    Ok((entry, compiled))
}

/// The bytecode of `tree`: from the cache, or built and compiled, then cached if there is room. `progress` is told
/// each [`Phase`] as it starts (`Checking` always, the others only on a miss).
pub async fn load_effective(
    env: &PipelineEnv,
    tree: &Tree,
    progress: impl Fn(Phase),
) -> Result<Loaded, PipelineError> {
    load_with(env, tree_hash(tree), TreeSource::Ready(tree), progress).await
}

/// [`load_effective`] for a caller that knows the tree's hash ([`pidroid_bundle::tree_hash_of_digests`], from the
/// base manifest and the overlay) without having read the tree: `load` reads it, and only when the cache misses.
/// The tree `load` returns must be the one `tree_hash` names (the caller checks its files against the digests it
/// hashed), or the cache would hold another tree's build under this key.
pub async fn load_effective_lazy(
    env: &PipelineEnv,
    tree_hash: [u8; 32],
    load: impl FnOnce() -> Result<Tree, PipelineError> + Send + 'static,
    progress: impl Fn(Phase),
) -> Result<Loaded, PipelineError> {
    load_with(env, tree_hash, TreeSource::Lazy(Box::new(load)), progress).await
}

/// Where a load gets its tree when the cache misses.
enum TreeSource<'a> {
    Ready(&'a Tree),
    Lazy(Box<dyn FnOnce() -> Result<Tree, PipelineError> + Send>),
}

async fn load_with(
    env: &PipelineEnv,
    tree_hash: [u8; 32],
    source: TreeSource<'_>,
    progress: impl Fn(Phase),
) -> Result<Loaded, PipelineError> {
    progress(Phase::Checking);
    let key = env.key_of(tree_hash);
    let cache = env.cache.clone();
    let looked = key.clone();
    let hit = tokio::task::spawn_blocking(move || cache.get(&looked))
        .await
        .map_err(|e| PipelineError::Disk(format!("reading the cache failed: {e}")))?;
    if let Some(CachedBuild {
        entry,
        chunks,
        derived,
    }) = hit
    {
        return Ok(Loaded {
            entry,
            chunks,
            key,
            derived: Arc::new(derived),
            from_cache: true,
        });
    }

    let read;
    let tree: &Tree = match source {
        TreeSource::Ready(tree) => tree,
        TreeSource::Lazy(load) => {
            read = tokio::task::spawn_blocking(load)
                .await
                .map_err(|e| PipelineError::Disk(format!("reading the tree failed: {e}")))??;
            &read
        }
    };
    let (entry, compiled) =
        build_and_compile(&env.converter, &env.compiler, tree, &progress).await?;

    // What the compiled build says of itself, and what the tree says: the core's registry, import map, tool views and
    // skills are these, never files from the APK's own build. A build whose description is refused is not cached.
    let described = env
        .compiler
        .describe(&entry, &compiled)
        .await
        .map_err(|e| match e {
            CompileError::Rejected(m) => PipelineError::Build(m),
            CompileError::Unavailable(m) => {
                PipelineError::Unavailable(format!("the build could not describe itself ({m})"))
            }
        })?;
    let js: JsDerived = serde_json::from_str(&described).map_err(|e| {
        PipelineError::Build(format!(
            "the build's description of itself (describeDerived) is not what PiDroid expects: {e}"
        ))
    })?;
    let stat =
        pidroid_bundle::derive_static(tree).map_err(|e| PipelineError::Build(e.to_string()))?;
    let derived = Derived::compute(js, stat).map_err(|e| match e {
        DerivedError::Catalog(m) | DerivedError::Invalid(m) => PipelineError::Build(m),
    })?;
    let loaded = Loaded {
        entry,
        chunks: compiled,
        key,
        derived: Arc::new(derived),
        from_cache: false,
    };

    save(env.cache.clone(), loaded.clone()).await;
    Ok(loaded)
}

/// Caches `loaded`, keeping this build and the one before it. The cache only saves the next start a build, so a
/// write that fails (a full disk) is logged and the load goes on with the code in memory.
async fn save(cache: Arc<BytecodeCache>, loaded: Loaded) {
    let written = tokio::task::spawn_blocking(move || {
        let Loaded {
            entry,
            chunks,
            key,
            derived,
            ..
        } = loaded;
        cache.put(
            &key,
            &CachedBuild {
                entry,
                chunks,
                derived: (*derived).clone(),
            },
        )?;
        // Keep this build and the one before it; an edit and its revert both stay hits.
        let mut keep = vec![key.clone()];
        keep.extend(cache.previous(&key));
        cache.evict(&keep);
        Ok::<(), std::io::Error>(())
    })
    .await
    .unwrap_or_else(|e| Err(std::io::Error::other(e)));
    if let Err(e) = written {
        log::warn!(target: "pidroid::jsbuild", "caching the build failed, so the next start builds again: {e}");
    }
}

/// What the UI shows of the load ([`crate::ui::api::js_build_status`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsStatus {
    /// Nothing is being built (a cache hit is `Building(Checking)` for a moment, which the UI
    /// does not show).
    Idle,
    Building(Phase),
    Failed {
        message: String,
        retryable: bool,
    },
}

/// The load's status, watched by the UI. Cloning shares it.
#[derive(Clone)]
pub struct JsStatusHub(Arc<tokio::sync::watch::Sender<JsStatus>>);

impl Default for JsStatusHub {
    fn default() -> Self {
        Self(Arc::new(tokio::sync::watch::Sender::new(JsStatus::Idle)))
    }
}

impl JsStatusHub {
    pub fn set(&self, status: JsStatus) {
        self.0.send_replace(status);
    }

    pub fn get(&self) -> JsStatus {
        self.0.borrow().clone()
    }

    pub fn watch(&self) -> tokio::sync::watch::Receiver<JsStatus> {
        self.0.subscribe()
    }

    /// [`Self::load`] for [`load_effective_lazy`].
    pub async fn load_lazy(
        &self,
        env: &PipelineEnv,
        tree_hash: [u8; 32],
        load: impl FnOnce() -> Result<Tree, PipelineError> + Send + 'static,
    ) -> Result<Loaded, PipelineError> {
        let out =
            load_effective_lazy(env, tree_hash, load, |p| self.set(JsStatus::Building(p))).await;
        self.set(match &out {
            Ok(_) => JsStatus::Idle,
            Err(e) => JsStatus::Failed {
                message: e.to_string(),
                retryable: e.retryable(),
            },
        });
        out
    }

    /// Loads `tree` as [`load_effective`] does, showing each phase and ending `Idle` or `Failed`.
    pub async fn load(&self, env: &PipelineEnv, tree: &Tree) -> Result<Loaded, PipelineError> {
        let out = load_effective(env, tree, |p| self.set(JsStatus::Building(p))).await;
        self.set(match &out {
            Ok(_) => JsStatus::Idle,
            Err(e) => JsStatus::Failed {
                message: e.to_string(),
                retryable: e.retryable(),
            },
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::convert::{ConvertError, Converter};
    use pidroid_bundle::BuildOutput;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    /// A loop at load time spends the budget; asking again gives the same answer, so it is not "try again".
    #[test]
    fn a_spent_budget_while_describing_is_the_codes_fault() {
        for e in [RuntimeError::CpuBudgetExceeded, RuntimeError::HeapExhausted] {
            assert!(matches!(describe_error(e), CompileError::Rejected(_)));
        }
        assert!(matches!(
            describe_error(RuntimeError::Poisoned),
            CompileError::Unavailable(_)
        ));
    }
    /// A converter that counts its builds and answers with `result`.
    struct Counting {
        calls: AtomicUsize,
        result: Mutex<Box<dyn Fn() -> Result<BuildOutput, BundleError> + Send>>,
    }

    impl Counting {
        fn new(
            result: impl Fn() -> Result<BuildOutput, BundleError> + Send + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                result: Mutex::new(Box::new(result)),
            })
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Converter for Counting {
        fn run(
            &self,
            _: pidroid_convert_wire::Op,
            _: &[u8],
            _: usize,
            _: Duration,
        ) -> Result<Vec<u8>, ConvertError> {
            Err(ConvertError::Failed("not used".into()))
        }
        fn bundle(&self, _: &[u8], _: Duration) -> Result<BuildOutput, BundleError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.result.lock().unwrap())()
        }
    }

    /// Compiles by labelling: each module's "bytecode" is its name and source, so a test can tell
    /// what was compiled without an engine.
    struct Labelling {
        calls: AtomicUsize,
        fail: Option<CompileError>,
        /// How many times it was asked to describe, and what that answers instead of the fixture's.
        described: AtomicUsize,
        fail_describe: Option<CompileError>,
    }

    #[async_trait::async_trait]
    impl BundleCompiler for Labelling {
        async fn compile(
            &self,
            entry: &str,
            chunks: &[(String, String)],
        ) -> Result<Vec<(String, Vec<u8>)>, CompileError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(f) = &self.fail {
                return Err(f.clone());
            }
            let mut out = vec![("agent".to_string(), format!("agent:{entry}").into_bytes())];
            out.extend(
                chunks
                    .iter()
                    .map(|(n, s)| (n.clone(), format!("{n}:{s}").into_bytes())),
            );
            Ok(out)
        }

        async fn describe(
            &self,
            _: &[u8],
            _: &[(String, Vec<u8>)],
        ) -> Result<String, CompileError> {
            self.described.fetch_add(1, Ordering::SeqCst);
            if let Some(f) = &self.fail_describe {
                return Err(f.clone());
            }
            Ok(serde_json::to_string(&super::super::derived::fixtures::js()).unwrap())
        }
    }

    fn small_build() -> BuildOutput {
        BuildOutput {
            entry: "agent.mjs".into(),
            entry_source: b"export const x = 1;\n".to_vec(),
            chunks: vec![
                ("chunks/a-1.mjs".into(), b"export const a = 1;\n".to_vec()),
                ("chunks/b-2.mjs".into(), b"export const b = 2;\n".to_vec()),
            ],
            report: vec![],
            inputs: vec![],
        }
    }

    /// A tree `derive_static` can read: the two built-ins of the derived fixture (`alpha` with a view), the one other
    /// extension, no stamped package.
    fn tree(text: &str) -> Tree {
        let mut t = Tree::default();
        t.files
            .insert("src/entry.ts".into(), text.as_bytes().to_vec());
        t.files.insert(
            "build-config.json".into(),
            br#"{"stampedPackages":[],"otherExtensions":{"tool-search":["tool_search"]}}"#.to_vec(),
        );
        t.files.insert(
            "src/builtins/alpha/package.json".into(),
            br#"{"name":"alpha","version":"1.0.0","pidroid":{"toolViews":{"look":{"displayName":"Look","icon":"search","summary":"{args.q}"}}}}"#.to_vec(),
        );
        t.files.insert(
            "src/builtins/beta/package.json".into(),
            br#"{"name":"beta","version":"2.0.0"}"#.to_vec(),
        );
        t
    }

    struct Rig {
        env: PipelineEnv,
        converter: Arc<Counting>,
        compiler: Arc<Labelling>,
        _dir: tempfile::TempDir,
    }

    fn rig_with(
        result: impl Fn() -> Result<BuildOutput, BundleError> + Send + 'static,
        compile_fail: Option<CompileError>,
    ) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let converter = Counting::new(result);
        let compiler = Arc::new(Labelling {
            calls: AtomicUsize::new(0),
            fail: compile_fail,
            described: AtomicUsize::new(0),
            fail_describe: None,
        });
        let env = PipelineEnv {
            converter: converter.clone(),
            compiler: compiler.clone(),
            cache: Arc::new(BytecodeCache::open(&dir.path().join("cache")).unwrap()),
            rolldown: "1.5.1".into(),
            quickjs: "0.15.0".into(),
            interface: 2,
        };
        Rig {
            env,
            converter,
            compiler,
            _dir: dir,
        }
    }

    fn rig() -> Rig {
        rig_with(|| Ok(small_build()), None)
    }

    fn no_progress(_: Phase) {}

    #[tokio::test]
    async fn lazy_load_reads_the_tree_only_on_a_miss_and_keys_like_the_eager_load() {
        let r = rig();
        let t = tree("one");
        let hash = pidroid_bundle::tree_hash_of_digests(&pidroid_bundle::file_digests(&t));
        let reads = Arc::new(AtomicUsize::new(0));
        let reader = |reads: &Arc<AtomicUsize>, t: &Tree| {
            let (reads, t) = (reads.clone(), t.clone());
            move || {
                reads.fetch_add(1, Ordering::SeqCst);
                Ok(t)
            }
        };
        let miss = load_effective_lazy(&r.env, hash, reader(&reads, &t), no_progress)
            .await
            .unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(r.converter.calls(), 1);
        // The eager load of the same tree is the same key, so it hits what the lazy one cached.
        let eager = load_effective(&r.env, &t, no_progress).await.unwrap();
        assert_eq!(eager.key, miss.key);
        assert_eq!(r.converter.calls(), 1);
        // A hit never reads the tree.
        let hit = load_effective_lazy(&r.env, hash, reader(&reads, &t), no_progress)
            .await
            .unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1, "a hit reads no tree");
        assert_eq!(hit.entry, miss.entry);
        // Another tree's hash is another key: the reader runs and a build happens.
        let other = tree("two");
        let other_hash =
            pidroid_bundle::tree_hash_of_digests(&pidroid_bundle::file_digests(&other));
        assert_ne!(other_hash, hash);
        let built = load_effective_lazy(&r.env, other_hash, reader(&reads, &other), no_progress)
            .await
            .unwrap();
        assert_ne!(built.key, miss.key);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert_eq!(r.converter.calls(), 2);
    }

    #[tokio::test]
    async fn lazy_load_reports_a_tree_that_cannot_be_read() {
        let r = rig();
        let err = load_effective_lazy(
            &r.env,
            [7u8; 32],
            || Err(PipelineError::Damaged("damaged".into())),
            no_progress,
        )
        .await
        .unwrap_err();
        assert_eq!(err, PipelineError::Damaged("damaged".into()));
        assert!(!err.retryable());
        assert_eq!(r.converter.calls(), 0);
    }

    #[tokio::test]
    async fn cold_build_then_hit() {
        let r = rig();
        let t = tree("one");
        let first = load_effective(&r.env, &t, no_progress).await.unwrap();
        assert_eq!(r.converter.calls(), 1);
        assert_eq!(r.compiler.calls.load(Ordering::SeqCst), 1);
        assert_eq!(first.chunks.len(), 2);
        assert_eq!(first.chunks[0].0, "chunks/a-1.mjs");
        assert!(first.entry.starts_with(b"agent:"));
        // The second call is answered from the cache: no converter, no compile, the same bytes.
        let second = load_effective(&r.env, &t, no_progress).await.unwrap();
        assert_eq!(r.converter.calls(), 1);
        assert_eq!(r.compiler.calls.load(Ordering::SeqCst), 1);
        assert!(!first.from_cache && second.from_cache);
        assert_eq!(second.entry, first.entry);
        assert_eq!(second.chunks, first.chunks);
        assert_eq!(second.key, first.key);
        assert_eq!(second.derived, first.derived);
        // What the build derived is cached with it: the hit does not ask the build again.
        assert_eq!(r.compiler.described.load(Ordering::SeqCst), 1);
        assert_eq!(first.derived.builtins["alpha"], ["look"]);
        assert_eq!(first.derived.builtins["tool-search"], ["tool_search"]);
        assert_eq!(first.derived.tool_view_list().len(), 1);
    }

    /// A build whose description cannot be used is not cached: a refused catalog is the user's to fix (not
    /// retryable), a runtime that could not answer is retried.
    #[tokio::test]
    async fn a_build_that_cannot_describe_itself_is_not_cached() {
        let mut r = rig();
        let t = tree("x");
        let compiler = Arc::new(Labelling {
            calls: AtomicUsize::new(0),
            fail: None,
            described: AtomicUsize::new(0),
            fail_describe: Some(CompileError::Unavailable("the child died".into())),
        });
        r.env.compiler = compiler.clone();
        let err = load_effective(&r.env, &t, no_progress).await.unwrap_err();
        assert!(
            matches!(err, PipelineError::Unavailable(_)) && err.retryable(),
            "{err:?}"
        );
        assert!(r.env.cache.get(&r.env.key(&t)).is_none());
        // A description that is not JSON of the shape is a refusal of the build.
        let compiler = Arc::new(Labelling {
            calls: AtomicUsize::new(0),
            fail: None,
            described: AtomicUsize::new(0),
            fail_describe: Some(CompileError::Rejected("describeDerived: boom".into())),
        });
        r.env.compiler = compiler;
        let err = load_effective(&r.env, &t, no_progress).await.unwrap_err();
        assert_eq!(err, PipelineError::Build("describeDerived: boom".into()));
        assert!(!err.retryable());
        assert!(r.env.cache.get(&r.env.key(&t)).is_none());
    }

    /// The real base, built by Rolldown and compiled by this process's own QuickJS (memoized per
    /// test process): the pipeline's output boots as it is, and a second call is a hit.
    #[cfg(all(feature = "test-hooks", feature = "convert-child"))]
    #[tokio::test]
    async fn cold_build_of_the_real_base_then_hit() {
        let Some(sources) = crate::jsbuild::test_support::base_sources() else {
            return;
        };
        let r = rig_with(
            || Ok(crate::jsbuild::test_support::base_build().unwrap().clone()),
            None,
        );
        let env = PipelineEnv {
            compiler: Arc::new(crate::jsbuild::test_support::MemoCompiler),
            ..r.env
        };
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js");
        let t = Tree::from_dir(&root, None).unwrap();
        let first = load_effective(&env, &t, no_progress).await.unwrap();
        assert_eq!(first.chunks.len(), sources.1.len());
        assert!(first.entry.len() > 1000);
        let second = load_effective(&env, &t, no_progress).await.unwrap();
        assert!(!first.from_cache && second.from_cache);
        assert_eq!(second.entry, first.entry);
        assert_eq!(second.chunks, first.chunks);
        assert_eq!(second.key, first.key);
        assert_eq!(second.derived, first.derived);
        assert_eq!(r.converter.calls(), 1);
        // The registry is the build's own: the real built-ins, the real import map, the real skills.
        assert!(
            first.derived.builtins["a2ui"].contains(&"render_ui".to_string()),
            "{:?}",
            first.derived.builtins["a2ui"]
        );
        // A built-in that declares a provider is listed under the name `installBuiltin` is given (the extension's
        // own name is checked against it in JS), and the declarations the app reads before its first boot, from
        // the embedded base, are the ones this build derives.
        assert_eq!(
            first.derived.builtins["tinfoil"],
            ["tinfoil_status", "web_search", "tinfoil_web_fetch"]
        );
        assert_eq!(first.derived.providers["tinfoil"][0].id, "ext-tinfoil");
        assert_eq!(
            &first.derived.providers,
            crate::providers::extension::embedded_builtin_providers()
        );
        assert!(first.derived.api_stamp.contains(" map:"));
        assert!(first
            .derived
            .skills
            .iter()
            .any(|s| s.name == "a2ui" && s.files.contains_key("SKILL.md")));
    }

    #[tokio::test]
    async fn edit_changes_the_key() {
        let r = rig();
        let (a, b) = (tree("one"), tree("two"));
        let ka = load_effective(&r.env, &a, no_progress).await.unwrap().key;
        let kb = load_effective(&r.env, &b, no_progress).await.unwrap().key;
        assert_ne!(ka, kb);
        assert_ne!(ka.dir_name(), kb.dir_name());
        // The edit built again; both stay cached (the current and the previous build).
        assert_eq!(r.converter.calls(), 2);
        load_effective(&r.env, &a, no_progress).await.unwrap();
        load_effective(&r.env, &b, no_progress).await.unwrap();
        assert_eq!(r.converter.calls(), 2);
        // A third tree evicts the oldest of the three.
        std::thread::sleep(Duration::from_millis(30));
        load_effective(&r.env, &tree("three"), no_progress)
            .await
            .unwrap();
        assert_eq!(r.converter.calls(), 3);
        assert!(r.env.cache.get(&kb).is_some());
        assert!(r.env.cache.get(&ka).is_none());
        // Another Rolldown, QuickJS or interface is another key for the same tree.
        let mut other = r.env.key(&b);
        other.rolldown = "1.6.0".into();
        assert_ne!(other, r.env.key(&b));
        assert_ne!(other.dir_name(), r.env.key(&b).dir_name());
    }

    #[tokio::test]
    async fn build_error_surfaces_agent_readable_text() {
        let text = "src/tools/a.ts imports ./b, which is not in the tree";
        let r = rig_with(|| Err(BundleError::Refused(text.into())), None);
        let err = load_effective(&r.env, &tree("x"), no_progress)
            .await
            .unwrap_err();
        assert_eq!(err, PipelineError::Build(text.into()));
        assert!(!err.retryable());
        assert!(err.to_string().contains(text));
        // Nothing was compiled or cached.
        assert_eq!(r.compiler.calls.load(Ordering::SeqCst), 0);
        assert!(r.env.cache.get(&r.env.key(&tree("x"))).is_none());
        // A compile failure is the compiler's text, and not retryable either.
        let r = rig_with(
            || Ok(small_build()),
            Some(CompileError::Rejected(
                "compiling agent: SyntaxError: unexpected token".into(),
            )),
        );
        let err = load_effective(&r.env, &tree("x"), no_progress)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            PipelineError::Compile("compiling agent: SyntaxError: unexpected token".into())
        );
        assert!(!err.retryable());
    }

    #[tokio::test]
    async fn converter_killed_is_retryable_and_leaves_no_cache_entry() {
        let r = rig_with(|| Err(BundleError::Killed), None);
        let t = tree("x");
        let err = load_effective(&r.env, &t, no_progress).await.unwrap_err();
        assert_eq!(err, PipelineError::ConverterKilled);
        assert!(err.retryable());
        assert!(r.env.cache.get(&r.env.key(&t)).is_none());
        let dirs: Vec<_> = std::fs::read_dir(r.env.cache.root())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(dirs, ["version"]);
        // A converter that could not answer is retryable too; the retry then succeeds.
        let fail = Arc::new(AtomicUsize::new(1));
        let f = fail.clone();
        let r = rig_with(
            move || {
                if f.fetch_sub(1, Ordering::SeqCst) > 0 {
                    Err(BundleError::Unavailable("timed out".into()))
                } else {
                    Ok(small_build())
                }
            },
            None,
        );
        let err = load_effective(&r.env, &t, no_progress).await.unwrap_err();
        assert!(err.retryable(), "{err}");
        load_effective(&r.env, &t, no_progress).await.unwrap();
    }

    /// Only a build that was never started says nothing was tried.
    #[test]
    fn a_memory_refusal_is_told_from_a_build_stopped_for_memory() {
        for started in [false, true] {
            let e = PipelineError::from(BundleError::Memory {
                needed: 2,
                free: 1,
                started,
            });
            assert_eq!(e.refused_for_memory(), !started);
            assert!(e.retryable());
        }
    }

    /// A deterministic Rolldown failure is not retryable, however the converter reports it: a
    /// panic (exit 101) and the build's own error are refusals; a signal or another exit is a kill.
    #[test]
    fn deterministic_rolldown_failures_are_not_retryable() {
        struct Fails(ConvertError);
        impl Converter for Fails {
            fn run(
                &self,
                _: pidroid_convert_wire::Op,
                _: &[u8],
                _: usize,
                _: Duration,
            ) -> Result<Vec<u8>, ConvertError> {
                Err(self.0.clone())
            }
        }
        let map = |e: ConvertError| {
            let err = Fails(e).bundle(b"tar", Duration::from_secs(1)).unwrap_err();
            PipelineError::from(err)
        };
        let panicked = map(ConvertError::Panicked(
            "exit status: 101: thread 'main' panicked at rolldown/src/x.rs:1".into(),
        ));
        assert!(matches!(panicked, PipelineError::Build(_)), "{panicked:?}");
        assert!(!panicked.retryable());
        let exit2 = map(ConvertError::Failed(
            "exit status: 2: FAILED: bad input".into(),
        ));
        assert!(matches!(exit2, PipelineError::Build(_)));
        assert!(!exit2.retryable());
        for killed in [
            ConvertError::Crashed("signal 9".into()),
            ConvertError::Crashed("signal 6".into()),
            ConvertError::Crashed("exit status: 137: ".into()),
        ] {
            let e = map(killed.clone());
            assert_eq!(e, PipelineError::ConverterKilled, "{killed:?}");
            assert!(e.retryable());
        }
        assert!(map(ConvertError::Timeout).retryable());
        assert!(map(ConvertError::Busy).retryable());
        // Android: a panic its JNI entry caught arrives as the service's plain `Failed` (a
        // refusal); a dead service is `Crashed` (retryable); the bridge's own upcall error is
        // not the tree's fault.
        let caught = map(ConvertError::Failed(
            "convert failed: panicked at rolldown".into(),
        ));
        assert!(
            matches!(caught, PipelineError::Build(_)) && !caught.retryable(),
            "{caught:?}"
        );
        let dead = map(ConvertError::Crashed(
            "call: android.os.DeadObjectException".into(),
        ));
        assert_eq!(dead, PipelineError::ConverterKilled);
        let upcall = map(ConvertError::Failed("convert: JNI call failed".into()));
        assert!(upcall.retryable(), "{upcall:?}");
    }

    /// The real child runner reports Rust's panic exit status as `Panicked`, from the exit code
    /// and not the message, and any other exit as a crash.
    #[cfg(unix)]
    #[test]
    fn child_runner_classifies_exit_codes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let run = |code: i32| {
            let exe = dir.path().join(format!("exit{code}"));
            std::fs::write(
                &exe,
                format!("#!/bin/sh\ncat >/dev/null\necho boom >&2\nexit {code}\n"),
            )
            .unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
            crate::convert::ChildRunner::new(exe)
                .bundle(b"tar", Duration::from_secs(10))
                .unwrap_err()
        };
        let panicked = PipelineError::from(run(101));
        assert!(
            matches!(panicked, PipelineError::Build(_)) && !panicked.retryable(),
            "{panicked:?}"
        );
        assert_eq!(
            PipelineError::from(run(137)),
            PipelineError::ConverterKilled
        );
        assert_eq!(PipelineError::from(run(1)), PipelineError::ConverterKilled);
    }

    /// A compile child that did not start, died or passed its wall is retryable; only the
    /// engine's own error is the sources' fault.
    #[test]
    fn compile_child_failures_are_retryable() {
        use pidroid_runtime::runtime::RuntimeError;
        let no_child = format!("{}: spawn failed", crate::runtime_child::NO_CHILD);
        for e in [
            RuntimeError::Js(no_child),
            RuntimeError::Poisoned,
            RuntimeError::HeapExhausted,
            RuntimeError::CpuBudgetExceeded,
        ] {
            let c = compile_error(e.clone());
            assert!(matches!(c, CompileError::Unavailable(_)), "{e:?}");
        }
        assert_eq!(
            compile_error(RuntimeError::Js("SyntaxError: x".into())),
            CompileError::Rejected("SyntaxError: x".into())
        );
    }

    #[tokio::test]
    async fn compile_unavailable_is_retryable_and_rejected_is_not() {
        let r = rig_with(
            || Ok(small_build()),
            Some(CompileError::Unavailable("the child died".into())),
        );
        let err = load_effective(&r.env, &tree("x"), no_progress)
            .await
            .unwrap_err();
        assert!(matches!(err, PipelineError::Unavailable(_)), "{err:?}");
        assert!(err.retryable());
    }

    #[tokio::test]
    async fn a_failed_cache_write_still_returns_the_build() {
        let r = rig();
        let t = tree("x");
        r.env.cache.fail_next_put(std::io::ErrorKind::StorageFull);
        let first = load_effective(&r.env, &t, no_progress).await.unwrap();
        assert!(!first.from_cache);
        assert!(r.env.cache.get(&r.env.key(&t)).is_none());
        // With room, the next load builds again and caches it.
        let second = load_effective(&r.env, &t, no_progress).await.unwrap();
        assert_eq!(second.entry, first.entry);
        assert_eq!(second.chunks, first.chunks);
        assert!(!second.from_cache);
        assert_eq!(r.converter.calls(), 2);
        assert!(r.env.cache.get(&r.env.key(&t)).is_some());
    }

    #[tokio::test]
    async fn progress_phases_arrive_in_order() {
        let r = rig();
        let seen = Mutex::new(Vec::new());
        let note = |p| seen.lock().unwrap().push(p);
        let t = tree("x");
        load_effective(&r.env, &t, note).await.unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            [Phase::Checking, Phase::Bundling, Phase::Compiling]
        );
        // A hit shows only the check, and the hub ends Idle.
        seen.lock().unwrap().clear();
        load_effective(&r.env, &t, note).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), [Phase::Checking]);
        let hub = JsStatusHub::default();
        let rx = hub.watch();
        assert_eq!(hub.get(), JsStatus::Idle);
        hub.load(&r.env, &tree("y")).await.unwrap();
        assert!(rx.has_changed().unwrap());
        assert_eq!(hub.get(), JsStatus::Idle);
        let bad = rig_with(|| Err(BundleError::Killed), None);
        let hub = JsStatusHub::default();
        hub.load(&bad.env, &t).await.unwrap_err();
        assert!(matches!(
            hub.get(),
            JsStatus::Failed {
                retryable: true,
                ..
            }
        ));
    }

    #[test]
    fn chunk_names_are_plain() {
        assert!(plain_chunk_name("chunks/a-1.mjs"));
        assert!(plain_chunk_name("chunks/pi-ai_x.2f.mjs"));
        for bad in [
            "a.mjs",
            "chunks/../x.mjs",
            "chunks/.x.mjs",
            "chunks/a/b.mjs",
            "chunks/a.js",
            "chunks/a b.mjs",
        ] {
            assert!(!plain_chunk_name(bad), "{bad}");
        }
    }
}
