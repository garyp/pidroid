//! The JS runtime: one QuickJS-ng runtime per actor thread, driven by tokio.

#[cfg(feature = "engine")]
mod actor;
mod cpu;
#[cfg(feature = "engine")]
mod quickjs;
mod sandbox;

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use futures::FutureExt;

#[cfg(feature = "engine")]
pub use actor::RuntimeHandle;
pub use cpu::ThreadCpuClock;
#[cfg(feature = "engine")]
pub use quickjs::{check_bytecode_header, compile_modules};
#[cfg(feature = "engine")]
pub use sandbox::QuickJsSandbox;
pub use sandbox::{
    SandboxError, SandboxJob, SandboxLimits, SandboxRuntime, SANDBOX_HEAP_BYTES, SANDBOX_WALL,
};

/// What a runtime that hit a limit knows about it, for the bug report's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitStats {
    /// The CPU budget ran out (otherwise the heap cap was reached).
    pub cpu: bool,
    /// Bytes in use when the heap cap refused the last allocation; `None` for a CPU limit.
    pub heap_used: Option<u64>,
}

/// Resource limits for one runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeLimits {
    /// QuickJS heap cap in bytes.
    pub heap_bytes: usize,
    /// Thread-CPU budget per slice (a slice starts whenever Rust hands control to JS).
    pub cpu_slice: Duration,
    /// Thread-CPU budget of the slice that loads a [`Trust::Bundled`] module.
    pub trusted_load_slice: Duration,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            heap_bytes: 256 * 1024 * 1024,
            cpu_slice: Duration::from_secs(2),
            trusted_load_slice: Duration::from_secs(20),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeError {
    #[error("runtime heap exhausted")]
    HeapExhausted,
    #[error("runtime CPU budget exceeded")]
    CpuBudgetExceeded,
    #[error("runtime is poisoned")]
    Poisoned,
    #[error("js error: {0}")]
    Js(String),
}

/// One message across the runtime boundary (spec §6.3): boundary-encoded JSON plus the raw byte
/// buffers its `{"$buf": i}` tags index (see [`crate::boundary`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub json: String,
    pub bufs: Vec<Vec<u8>>,
}

impl Message {
    /// A message without buffers.
    pub fn json(json: impl Into<String>) -> Self {
        Self {
            json: json.into(),
            bufs: Vec::new(),
        }
    }

    /// Total bytes of the attached buffers.
    pub fn buf_bytes(&self) -> usize {
        self.bufs.iter().map(Vec::len).sum()
    }
}

impl From<String> for Message {
    fn from(json: String) -> Self {
        Self::json(json)
    }
}

impl From<&str> for Message {
    fn from(json: &str) -> Self {
        Self::json(json)
    }
}

/// Most bytes the buffers of one message may hold in total, in either direction. Over it, a
/// host call rejects `LimitExceeded` (without running the host function, for a request).
pub const MAX_CALL_BYTES: usize = 32 << 20;

/// Most buffers JS may attach to one host call. Over it, the call rejects `LimitExceeded`
/// before any buffer is read.
pub const MAX_CALL_BUFS: usize = 1024;

/// A host function exposed to JS as
/// `globalThis.__host.<name>(json: string, bufs?: Uint8Array[]): Promise<[string, Uint8Array[]]>`.
/// It takes and returns one [`Message`]; `Err(msg)` rejects with `new Error(msg)`.
pub type HostFn = Arc<dyn Fn(Message) -> BoxFuture<'static, Result<Message, String>> + Send + Sync>;

/// A [`HostFn`] for a host function that carries no bytes: a message with buffers is refused
/// with `BadHandle`, and the reply has none.
pub fn json_host_fn<F, Fut>(f: F) -> HostFn
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<String, String>> + Send + 'static,
{
    refuse_bufs(Arc::new(move |m: Message| {
        f(m.json).map(|r| r.map(Message::json)).boxed()
    }))
}

/// `f`, refusing a request that carries buffers with `BadHandle` (its reply may still carry
/// some). For host functions whose arguments hold no bytes.
pub fn refuse_bufs(f: HostFn) -> HostFn {
    Arc::new(move |m: Message| {
        if !m.bufs.is_empty() {
            return futures::future::ready(Err(
                "BadHandle: this host function takes no buffers".to_string()
            ))
            .boxed();
        }
        f(m)
    })
}

/// The host functions a runtime is spawned with, by name.
pub type HostTable = HashMap<String, HostFn>;

/// Where a module's source comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// Shipped inside the core (the embedded agent bundle).
    Bundled,
    /// Anything else: extensions, test probes.
    Untrusted,
}

/// What a module is loaded from.
pub enum ModuleCode {
    Source(String),
    /// QuickJS bytecode; QuickJS keeps pointing into it, hence `'static` (see
    /// [`AgentRuntime::load_bytecode`], which leaks the bytes it is given). The QuickJS runtime
    /// reads it only if it passes the header check and was compiled under the name it is loaded as.
    Bytecode(&'static [u8]),
}

/// A JS runtime as the agent sees it (spec §6.3): message-only. Nothing crosses but module
/// source, export names and [`Message`]s (boundary-encoded JSON plus raw byte buffers).
#[async_trait::async_trait]
pub trait AgentRuntime: Send + Sync {
    /// Declares and evaluates an ES module (awaiting top-level await) under `name`.
    async fn load_module(
        &self,
        name: &str,
        source: String,
        trust: Trust,
    ) -> Result<(), RuntimeError>;
    /// Loads an ES module from QuickJS bytecode written by this build's compiler
    /// ([`AgentRuntime::compile_bundle`], in this process or a runtime child of the same build)
    /// and evaluates it like [`AgentRuntime::load_module`]. The bytes are leaked into a `'static`
    /// buffer that the runtime keeps for its lifetime (QuickJS points into them; a child process
    /// frees them when it exits). QuickJS does not verify bytecode: the runtime refuses bytes
    /// that cannot be this build's (a short slice, another version byte) and bytecode compiled
    /// under another name than `name` (QuickJS registers the compiled-in name), and nothing deeper
    /// can be checked, so the bytes must come from this build's compiler. A load failure is an
    /// error; there is no fallback to source.
    async fn load_bytecode(
        &self,
        name: &str,
        bytecode: Vec<u8>,
        trust: Trust,
    ) -> Result<(), RuntimeError>;
    /// Compiles PiDroid's JS to QuickJS bytecode, in the runtime's own process: `entry` as the
    /// module `agent`, each of `modules` (name, source) under its own name (the manifest's
    /// `chunks/<file>.mjs`). Returns `agent` first, then the modules in order. Every module is
    /// compiled in a runtime of its own, with `strip_source` and little-endian. The bytes load with [`AgentRuntime::load_bytecode`], here
    /// or in a later process of the same build; a runtime that cannot compile refuses.
    async fn compile_bundle(
        &self,
        _entry: &str,
        _modules: &[(String, String)],
    ) -> Result<Vec<(String, Vec<u8>)>, RuntimeError> {
        Err(RuntimeError::Js("this runtime cannot compile".into()))
    }
    /// Calls export `export` of module `module`. `args.json` is a boundary-encoded JSON array,
    /// spread as arguments; the (awaited) return value comes back boundary-encoded.
    async fn call(
        &self,
        module: &str,
        export: &str,
        args: Message,
    ) -> Result<Message, RuntimeError>;
    /// Stops the runtime and waits until it and its host functions are gone. Later calls fail
    /// with [`RuntimeError::Poisoned`].
    async fn shutdown(&self);
    /// The limits this runtime was spawned with.
    fn limits(&self) -> RuntimeLimits;
    /// `Some` once the runtime hit a limit (its CPU budget or heap cap), holding the installed
    /// extension (`<name>@<version>`) whose code was on the JS stack then, if any: the
    /// function the watchdog stopped, or the one whose allocation was refused. `None` while it
    /// has hit none (also when it was poisoned otherwise).
    fn limit_culprit(&self) -> Option<Option<String>> {
        None
    }
    /// `Some` once [`AgentRuntime::limit_culprit`] is.
    fn limit_stats(&self) -> Option<LimitStats> {
        None
    }
    /// For a runtime that can die on its own (one in a child process, which a crash, the
    /// system or a breach can end while nothing calls it): a receiver that turns `true` once
    /// it is dead, whatever ended it (its own [`AgentRuntime::shutdown`] too). `None` for a
    /// runtime that only fails when called (in process).
    fn death(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
        None
    }
}

/// Where a runtime's imports come from: QuickJS asks it to resolve every `import` (static or
/// dynamic) and to load each resolved name it has not loaded yet. A name it resolves to that is
/// already loaded (the bundle, `agent`, or any module given to [`AgentRuntime::load_module`]) is
/// reused without calling [`ModuleSource::load`]. Both run on the runtime thread, inside the
/// importing module's CPU slice. A refusal's text becomes the JS error.
pub trait ModuleSource: Send + Sync {
    /// The name of module `name` as imported by the module named `base`.
    fn resolve(&self, base: &str, name: &str) -> Result<String, String>;
    /// The code of resolved module `name`: ES module source, or bytecode, which the runtime
    /// checks as [`AgentRuntime::load_bytecode`] does.
    fn load(&self, name: &str) -> Result<ModuleCode, String>;
}

impl<M: ModuleSource + ?Sized> ModuleSource for Arc<M> {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        M::resolve(self, base, name)
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        M::load(self, name)
    }
}

/// The fewest bytes a module's bytecode can have: the version byte and QuickJS's headers. A real
/// module is far longer; the floor only refuses the obviously empty or cut-off before QuickJS
/// reads it (and a compile answer too short to be one).
pub const MIN_BYTECODE_BYTES: usize = 8;

/// The module name the agent bundle's entry is loaded under.
pub const AGENT_MODULE: &str = "agent";

/// Why [`AgentChunks`] refused an import.
pub const NOT_A_CHUNK: &str = "not an agent chunk";

/// The agent bundle's code as the core hands it to a runtime: the entry's bytecode and each
/// chunk's, by chunk name (`chunks/<file>.mjs`, as the build named them: a bundle built on the
/// phone has its own names). The bytecode is what [`AgentRuntime::compile_bundle`] returned, or
/// the core's cache holds for the same tree.
pub struct BundleCode {
    pub entry: Vec<u8>,
    pub chunks: Vec<(String, Vec<u8>)>,
    #[cfg(feature = "engine")]
    leaked: std::sync::OnceLock<LeakedBundle>,
}

/// [`BundleCode`] as `'static` slices, which a runtime in this process keeps pointing into.
#[cfg(feature = "engine")]
#[derive(Debug)]
pub struct LeakedBundle {
    pub entry: &'static [u8],
    pub chunks: Vec<(String, &'static [u8])>,
}

impl std::fmt::Debug for BundleCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundleCode")
            .field("entry_bytes", &self.entry.len())
            .field("chunks", &self.chunks.len())
            .finish()
    }
}

impl BundleCode {
    pub fn new(entry: Vec<u8>, chunks: Vec<(String, Vec<u8>)>) -> Self {
        Self {
            entry,
            chunks,
            #[cfg(feature = "engine")]
            leaked: std::sync::OnceLock::new(),
        }
    }

    /// The chunks' names, in order.
    pub fn chunk_names(&self) -> Vec<String> {
        self.chunks.iter().map(|(n, _)| n.clone()).collect()
    }

    /// The bytes as `'static` slices, leaked once per `BundleCode` (so once per build, however
    /// many runtimes in this process boot from it). Each passes the header check
    /// ([`check_bytecode_header`]). Only a runtime in this process needs it; one in a child
    /// process is sent the bytes.
    #[cfg(feature = "engine")]
    pub fn leaked(&self) -> Result<&LeakedBundle, RuntimeError> {
        if let Some(done) = self.leaked.get() {
            return Ok(done);
        }
        let made = LeakedBundle {
            entry: RuntimeHandle::leak_bytecode(self.entry.clone())?,
            chunks: self
                .chunks
                .iter()
                .map(|(n, b)| Ok((n.clone(), RuntimeHandle::leak_bytecode(b.clone())?)))
                .collect::<Result<_, RuntimeError>>()?,
        };
        Ok(self.leaked.get_or_init(|| made))
    }
}

/// What [`AgentChunks`] serves a chunk as.
enum ChunkCode {
    /// Names only: a [`ModuleCode::Bytecode`] with no bytes, for a runtime in a child process,
    /// which holds the bytes the core sent it ([`AgentRuntime::load_bytecode`]) and is told only
    /// the name.
    Names,
    /// The chunks' bytecode, for a runtime in this process.
    #[cfg(feature = "engine")]
    Bytecode(Vec<(String, &'static [u8])>),
    /// Test-only: the chunks' source.
    #[cfg(feature = "test-hooks")]
    Source(Vec<(String, String)>),
}

/// The [`ModuleSource`] of a runtime that loads the agent bundle (spec C24, plan 2g Decision
/// 24): it serves the bundle's chunks (named by the build that produced them) and passes every
/// other name to the source it wraps unchanged.
///
/// - A relative import from `agent` or from a chunk that lands in `chunks/` resolves to that
///   chunk's name; a chunk name the build does not have is refused ([`NOT_A_CHUNK`]).
/// - Any other module (an extension, a test probe, code `eval` compiled) naming a chunk, by its
///   name or a relative path into `chunks/`, is refused: only the bundle loads chunks.
/// - A name the wrapped source resolves to that is named like a chunk (a chunk name, alone
///   or as its last path segments, such as an extension's file `chunks/<name>-<hash>.mjs`) is
///   refused too, so an extension module can neither be nor pass for a chunk.
///
/// A chunk loads as bytecode (or, for a test, source); the runtime's bytecode check then admits
/// it only under its own name. A chunk the build does not have is never served: a missing chunk
/// is an error.
///
/// The bundle has non-literal `import(` sites (pi-ai's OAuth and Node module loaders); each is
/// called with a literal, but a shared-realm extension could steer one by patching built-ins.
/// That gains nothing: the result is either a chunk (the bundle's own bytecode) or a
/// name the wrapped source serves, which the extension could import itself (final review, T16).
pub struct AgentChunks<M: ModuleSource> {
    inner: M,
    names: std::collections::HashSet<String>,
    code: ChunkCode,
    /// The chunks loaded, in load order.
    #[cfg(feature = "test-hooks")]
    loaded: std::sync::Mutex<Vec<String>>,
}

impl<M: ModuleSource> AgentChunks<M> {
    fn make(inner: M, names: Vec<String>, code: ChunkCode) -> Self {
        Self {
            inner,
            names: names.into_iter().collect(),
            code,
            #[cfg(feature = "test-hooks")]
            loaded: Default::default(),
        }
    }

    /// The chunks `names`, each served as a bytecode with no bytes: for a runtime in a child
    /// process (see [`ChunkCode::Names`]); every other name from `inner`.
    pub fn new(inner: M, names: Vec<String>) -> Self {
        Self::make(inner, names, ChunkCode::Names)
    }

    /// `bundle`'s chunks as bytecode, for a runtime in this process; every other name from `inner`.
    #[cfg(feature = "engine")]
    pub fn with_bundle(inner: M, bundle: &BundleCode) -> Result<Self, RuntimeError> {
        let leaked = bundle.leaked()?;
        Ok(Self::make(
            inner,
            bundle.chunk_names(),
            ChunkCode::Bytecode(leaked.chunks.clone()),
        ))
    }

    /// Test-only: `chunks` (name, source) as source, for a runtime that loads the bundle's entry
    /// from source.
    #[cfg(feature = "test-hooks")]
    pub fn from_source(inner: M, chunks: Vec<(String, String)>) -> Self {
        Self::make(
            inner,
            chunks.iter().map(|(n, _)| n.clone()).collect(),
            ChunkCode::Source(chunks),
        )
    }

    /// The source this one wraps.
    pub fn inner(&self) -> &M {
        &self.inner
    }

    /// Test-only: the chunks loaded so far, by name, in load order.
    #[cfg(feature = "test-hooks")]
    pub fn loaded(&self) -> Vec<String> {
        self.loaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Whether `name` is one of the build's chunks.
    fn is_chunk(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// Whether `name` is a chunk name or ends with one after a `/`.
    fn named_like_chunk(&self, name: &str) -> bool {
        self.names.iter().any(|c| {
            name.strip_suffix(c.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
        })
    }
}

/// The path import `name` names from module `base`, if it is in the chunk directory: a relative
/// `name` (`./`, `../`) joined onto `base`'s directory, any other `name` itself. `None` for a
/// path outside `chunks/` or one that climbs above the root.
fn chunk_path(base: &str, name: &str) -> Option<String> {
    let path = if name.starts_with("./") || name.starts_with("../") {
        let mut parts: Vec<&str> = base.split('/').collect();
        parts.pop();
        for seg in name.split('/') {
            match seg {
                "." => {}
                ".." => {
                    parts.pop()?;
                }
                s => parts.push(s),
            }
        }
        parts.join("/")
    } else {
        name.to_string()
    };
    path.starts_with("chunks/").then_some(path)
}

impl<M: ModuleSource> ModuleSource for AgentChunks<M> {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        if let Some(path) = chunk_path(base, name) {
            let from_bundle = base == AGENT_MODULE || self.is_chunk(base);
            return if from_bundle && self.is_chunk(&path) {
                Ok(path)
            } else {
                Err(format!("{NOT_A_CHUNK}: {name}"))
            };
        }
        let resolved = self.inner.resolve(base, name)?;
        if self.named_like_chunk(&resolved) {
            return Err(format!("{NOT_A_CHUNK}: {name}"));
        }
        Ok(resolved)
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        if self.is_chunk(name) {
            #[cfg(feature = "test-hooks")]
            self.loaded
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(name.to_string());
            return match &self.code {
                ChunkCode::Names => Ok(ModuleCode::Bytecode(&[])),
                #[cfg(feature = "engine")]
                ChunkCode::Bytecode(chunks) => chunks
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, b)| ModuleCode::Bytecode(b))
                    .ok_or_else(|| format!("{name} has no bytecode")),
                #[cfg(feature = "test-hooks")]
                ChunkCode::Source(chunks) => chunks
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, s)| ModuleCode::Source(s.clone()))
                    .ok_or_else(|| format!("{name} has no source")),
            };
        }
        if self.named_like_chunk(name) {
            return Err(format!("{NOT_A_CHUNK}: {name}"));
        }
        self.inner.load(name)
    }
}

/// A [`ModuleSource`] with no modules of its own: it refuses every import ("imports are not
/// available") except the `(base, name)` pairs [`imports_core_module`] allows (test hooks only).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoModules;

const NO_IMPORTS: &str = "imports are not available";

impl ModuleSource for NoModules {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        if imports_core_module(base, name) {
            Ok(name.to_string())
        } else {
            Err(NO_IMPORTS.to_string())
        }
    }

    fn load(&self, _name: &str) -> Result<ModuleCode, String> {
        Err(NO_IMPORTS.to_string())
    }
}

/// Name prefix of the modules `Agent::debug_eval` loads (a counter follows). Test hooks only.
pub const DEBUG_EVAL_PREFIX: &str = "pidroid-debug-eval-";
/// Name prefix of the module `Agent::debug_load_module` loads to show the raw host table
/// (the test's module name follows). Test hooks only.
pub const DEBUG_SHOWN_PREFIX: &str = "pidroid-debug-shown-";

/// Whether module `base` may import the loaded core module `name` by name: an allow-list of
/// `(base, name)` pairs. In release builds nothing may. In test-hooks builds (debug APKs
/// included) only the probe modules the core's own test hooks load: `debug_eval` modules
/// (`pidroid-debug-eval-<n>`) may import `agent` and `pidroid-debug-host`, and the module
/// `debug_load_module` loads to show the host table (`pidroid-debug-shown-<name>`) may import
/// `pidroid-debug-host`. Every other base is refused, among them extension modules, code
/// compiled by `eval` or `new Function` (base `<input>`) and the bundle itself (`agent`).
pub fn imports_core_module(base: &str, name: &str) -> bool {
    if !cfg!(feature = "test-hooks") {
        return false;
    }
    let eval_probe = base
        .strip_prefix(DEBUG_EVAL_PREFIX)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let shown = base
        .strip_prefix(DEBUG_SHOWN_PREFIX)
        .is_some_and(|n| !n.is_empty());
    match name {
        "agent" => eval_probe,
        "pidroid-debug-host" => eval_probe || shown,
        _ => false,
    }
}

/// Makes runtimes; the agent spawns one at start and another after each discard.
pub trait RuntimeFactory: Send + Sync {
    /// Whether the runtimes this makes keep the bundle's chunk bytecode in the core's
    /// [`AgentChunks`] (a runtime in this process: the default) or hold the bytes the core sends
    /// them ([`AgentRuntime::load_bytecode`] under each chunk's name: a runtime in a child
    /// process, which returns `false`).
    fn chunks_in_core(&self) -> bool {
        true
    }
    /// Starts a runtime with `host` installed and its imports served by `modules`, blocking
    /// until it is ready.
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError>;
}

/// Spawns QuickJS runtimes ([`RuntimeHandle`]).
#[cfg(feature = "engine")]
#[derive(Debug, Clone, Copy, Default)]
pub struct QuickJsFactory;

#[cfg(feature = "engine")]
impl RuntimeFactory for QuickJsFactory {
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        Ok(Arc::new(RuntimeHandle::spawn_with_modules(
            limits, host, modules,
        )?))
    }
}

#[cfg(all(test, feature = "engine"))]
mod tests {
    use super::*;

    /// A wrapped source that resolves like a plain path loader: an absolute name from the root,
    /// a relative one against `base`'s directory, clamped at the root.
    struct Paths;

    impl ModuleSource for Paths {
        fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
            if let Some(abs) = name.strip_prefix('/') {
                return Ok(abs.to_string());
            }
            if !(name.starts_with("./") || name.starts_with("../")) {
                return Ok(name.to_string());
            }
            let mut parts: Vec<&str> = base.split('/').collect();
            parts.pop();
            for seg in name.split('/') {
                match seg {
                    "." => {}
                    ".." => {
                        parts.pop();
                    }
                    s => parts.push(s),
                }
            }
            Ok(parts.join("/"))
        }

        fn load(&self, name: &str) -> Result<ModuleCode, String> {
            Err(format!("no {name}"))
        }
    }

    /// The chunk resolver as a table (final review, T16): every base the bundle, a chunk or an
    /// extension has, against names that try to reach a chunk sideways.
    #[test]
    fn chunk_resolution_table() {
        let real = "chunks/api-1a2b3c.mjs";
        let chunks = AgentChunks::new(
            Paths,
            vec![real.to_string(), "chunks/other-4d5e6f.mjs".into()],
        );
        let file = real.strip_prefix("chunks/").expect("a chunks/ name");
        let ext = "ext:g@1/index.ts";
        let refused = |name: &str| Err::<String, String>(format!("{NOT_A_CHUNK}: {name}"));
        let ok = |s: &str| Ok::<String, String>(s.to_string());
        let cases: Vec<(&str, String, Result<String, String>)> = vec![
            // The bundle's own imports.
            ("agent", format!("./{real}"), ok(real)),
            (real, format!("./{file}"), ok(real)),
            (real, format!("../{real}"), ok(real)),
            // An unknown chunk, from the bundle or a chunk.
            (
                "agent",
                "./chunks/x-0000.mjs".into(),
                refused("./chunks/x-0000.mjs"),
            ),
            (
                real,
                "./chunks/x-0000.mjs".into(),
                refused("./chunks/x-0000.mjs"),
            ),
            (real, "./x-0000.mjs".into(), refused("./x-0000.mjs")),
            // An extension's own `chunks/` directory is its own (Lazy chunks Decision 3).
            (
                ext,
                "./chunks/x-0000.mjs".into(),
                ok("ext:g@1/chunks/x-0000.mjs"),
            ),
            // Climbing out of `chunks/` and back.
            ("agent", "./chunks/../agent".into(), ok("agent")),
            (
                real,
                "./chunks/../agent".into(),
                refused("./chunks/../agent"),
            ),
            // `..` above the root: not a chunk path, so the wrapped source resolves it, and a
            // result named like a chunk is refused.
            (
                "agent",
                format!("../{real}"),
                refused(&format!("../{real}")),
            ),
            (ext, format!("../{real}"), refused(&format!("../{real}"))),
            (
                "agent",
                format!("../../{real}"),
                refused(&format!("../../{real}")),
            ),
            (
                real,
                format!("../../{real}"),
                refused(&format!("../../{real}")),
            ),
            (
                ext,
                format!("../../{real}"),
                refused(&format!("../../{real}")),
            ),
            // Absolute, and with a query.
            ("agent", format!("/{real}"), refused(&format!("/{real}"))),
            (ext, format!("/{real}"), refused(&format!("/{real}"))),
            ("agent", format!("{real}?q"), refused(&format!("{real}?q"))),
            (real, format!("{real}?q"), refused(&format!("{real}?q"))),
            (ext, format!("{real}?q"), refused(&format!("{real}?q"))),
            // A chunk's bare manifest name, from an extension.
            (ext, real.to_string(), refused(real)),
        ];
        for (base, name, want) in cases {
            assert_eq!(chunks.resolve(base, &name), want, "{base} imports {name}");
        }
        assert!(chunks.named_like_chunk(real));
        assert!(chunks.named_like_chunk(&format!("ext:g@1/{real}")));
        assert!(!chunks.named_like_chunk(&format!("x{real}")));
        assert_eq!(chunk_path("agent", "../x"), None);
        assert_eq!(chunk_path(ext, &format!("./{real}")), None);
    }
}
