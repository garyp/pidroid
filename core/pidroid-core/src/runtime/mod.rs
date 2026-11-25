//! The JS runtime: one QuickJS-ng runtime per actor thread, driven by tokio.

mod actor;
mod quickjs;

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;

pub use actor::RuntimeHandle;

/// Resource limits for one runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeLimits {
    /// QuickJS heap cap in bytes.
    pub heap_bytes: usize,
    /// CPU budget per slice (a slice starts whenever Rust hands control to JS).
    pub cpu_slice: Duration,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            heap_bytes: 256 * 1024 * 1024,
            cpu_slice: Duration::from_secs(2),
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
