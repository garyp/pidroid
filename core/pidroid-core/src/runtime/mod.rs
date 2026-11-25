//! The JS runtime: one QuickJS-ng runtime per actor thread, driven by tokio.

mod actor;
mod cpu;
mod quickjs;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;

pub use actor::RuntimeHandle;
pub use cpu::{CpuAccount, ThreadCpuClock};

/// Resource limits for one runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeLimits {
    /// QuickJS heap cap in bytes.
    pub heap_bytes: usize,
    /// Thread-CPU budget per slice (a slice starts whenever Rust hands control to JS).
    pub cpu_slice: Duration,
    /// Thread-CPU budget of the slice that loads a [`Trust::Bundled`] module.
    pub trusted_load_slice: Duration,
    /// Wall-time denominator of the cumulative budget's drain rate.
    pub cpu_window: Duration,
    /// Capacity of the cumulative budget ([`CpuAccount`]): it drains
    /// `cpu_window_budget / cpu_window` per wall second and trips above this level.
    pub cpu_window_budget: Duration,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            heap_bytes: 256 * 1024 * 1024,
            cpu_slice: Duration::from_secs(2),
            trusted_load_slice: Duration::from_secs(20),
            cpu_window: Duration::from_secs(60),
            cpu_window_budget: Duration::from_secs(30),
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

/// A host function exposed to JS as `globalThis.__host.<name>(json: string): Promise<string>`.
/// It takes and returns one boundary-encoded JSON string; `Err(msg)` rejects with `new Error(msg)`.
pub type HostFn = Arc<dyn Fn(String) -> BoxFuture<'static, Result<String, String>> + Send + Sync>;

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

/// A JS runtime as the agent sees it (spec §6.3): message-only, strings in and strings out.
/// Nothing crosses but module source, export names and boundary-encoded JSON.
#[async_trait::async_trait]
pub trait AgentRuntime: Send + Sync {
    /// Declares and evaluates an ES module (awaiting top-level await) under `name`.
    async fn load_module(
        &self,
        name: &str,
        source: String,
        trust: Trust,
    ) -> Result<(), RuntimeError>;
    /// Calls export `export` of module `module`. `args_json` is a boundary-encoded JSON array,
    /// spread as arguments; the (awaited) return value comes back boundary-encoded.
    async fn call(
        &self,
        module: &str,
        export: &str,
        args_json: String,
    ) -> Result<String, RuntimeError>;
    /// Stops the runtime and waits until it and its host functions are gone. Later calls fail
    /// with [`RuntimeError::Poisoned`].
    async fn shutdown(&self);
    /// The limits this runtime was spawned with.
    fn limits(&self) -> RuntimeLimits;
}

/// Makes runtimes; the agent spawns one at start and another after each discard.
pub trait RuntimeFactory: Send + Sync {
    /// Starts a runtime with `host` installed, blocking until it is ready. `cpu` is the
    /// runtime's cumulative budget, shared with the blocking closures of `host`.
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        cpu: CpuAccount,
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
        cpu: CpuAccount,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        Ok(Arc::new(RuntimeHandle::spawn_with_cpu(limits, host, cpu)?))
    }
}
