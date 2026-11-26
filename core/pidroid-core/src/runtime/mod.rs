//! The JS runtime: one QuickJS-ng runtime per actor thread, driven by tokio.

mod actor;
mod cpu;
mod quickjs;

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use futures::FutureExt;

pub use actor::RuntimeHandle;
pub use cpu::ThreadCpuClock;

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
pub(crate) enum ModuleCode {
    Source(String),
    /// QuickJS bytecode; QuickJS keeps pointing into it.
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
    /// Loads an ES module from QuickJS bytecode written by this core's `rquickjs` (the agent
    /// bundle, compiled in `build.rs`) and evaluates it like [`AgentRuntime::load_module`].
    /// QuickJS keeps pointing into `bytecode`, hence `'static`. QuickJS does not verify
    /// bytecode, so the QuickJS runtime refuses any bytes but [`crate::agent::BUNDLE_BYTECODE`].
    /// A load failure is an error; there is no fallback to source.
    async fn load_bytecode(
        &self,
        name: &str,
        bytecode: &'static [u8],
        trust: Trust,
    ) -> Result<(), RuntimeError>;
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
}

/// Makes runtimes; the agent spawns one at start and another after each discard.
pub trait RuntimeFactory: Send + Sync {
    /// Starts a runtime with `host` installed, blocking until it is ready.
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError>;
}

/// Spawns QuickJS runtimes ([`RuntimeHandle`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct QuickJsFactory;

impl RuntimeFactory for QuickJsFactory {
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        Ok(Arc::new(RuntimeHandle::spawn(limits, host)?))
    }
}
