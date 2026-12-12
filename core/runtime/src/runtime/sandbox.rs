//! The sandbox runtime (spec §6.3, §7.8): one fresh QuickJS engine per job, on an actor thread
//! of its own (`pidroid-sandbox`) with its own heap cap and CPU watchdog. It holds no
//! capability but the host functions Rust installs for the job ([`SandboxJob::host`]): not the
//! agent's host table, leases, egress, secrets or VFS. Nothing is shared between jobs; the
//! engine is stopped before [`SandboxRuntime::run`] returns.
//!
//! Plan 2c runs codemode here. Upstream pi-codemode's `RemoteCodemodeSandbox`
//! (`dist/runtime/remote.d.ts` L16, 1.6.1 through 1.8.0) makes "one RPC call per execution":
//! `remote.execute(request, exchange)` runs the VM and calls back `exchange(messages)` once per
//! tool call and once with the terminal message. That maps onto one [`SandboxJob`] per
//! execution, `execute` as its `export`, and `exchange` as a job host function. Upstream's
//! remote side (`serveCodemodeRemote`) needs a quickjs-wasi wasm module
//! (`CodemodeServeOptions.wasm`, `remote.d.ts` L79-80; `WorkerData.wasm`,
//! `dist/runtime/protocol.d.ts`), so 2c writes its own remote side speaking that file's
//! `VmStartData`, `WorkerToHostMessage` and `HostToWorkerMessage`.

use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "engine")]
use super::{AgentChunks, RuntimeHandle, Trust, AGENT_MODULE};
use super::{BundleCode, HostTable, Message, ModuleSource, RuntimeError, RuntimeLimits};

/// The sandbox's heap cap.
pub const SANDBOX_HEAP_BYTES: usize = 128 << 20;
/// Wall time of one job, the bundle's load included.
pub const SANDBOX_WALL: Duration = Duration::from_secs(30);

/// Limits of one sandbox job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxLimits {
    /// The engine's heap cap and CPU slices.
    pub runtime: RuntimeLimits,
    /// Wall time of the whole job.
    pub wall: Duration,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            runtime: RuntimeLimits {
                heap_bytes: SANDBOX_HEAP_BYTES,
                cpu_slice: Duration::from_secs(2),
                trusted_load_slice: Duration::from_secs(20),
            },
            wall: SANDBOX_WALL,
        }
    }
}

/// One job: a fresh engine with exactly `host`, its imports from `modules`; optionally the
/// agent bundle (the core's bytecode, [`BundleCode`]) loaded as `agent` first (its chunks then
/// served by [`AgentChunks`] over `modules`); then `module` loaded and `export` called with
/// `args`.
pub struct SandboxJob {
    pub host: HostTable,
    pub modules: Arc<dyn ModuleSource>,
    pub bundle: Option<Arc<BundleCode>>,
    pub module: String,
    pub export: String,
    pub args: Message,
    pub limits: SandboxLimits,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxError {
    /// The CPU budget or heap cap was hit (also when the job's JS caught the `out of memory`
    /// error), or the engine died.
    #[error("used too much time or memory")]
    Limit,
    /// The job did not finish within [`SandboxLimits::wall`] (whole seconds).
    #[error("did not finish within {0} s")]
    TimedOut(u64),
    /// A load or call error, as JS reported it.
    #[error("{0}")]
    Js(String),
    #[error("the sandbox could not start: {0}")]
    Start(String),
}

impl From<RuntimeError> for SandboxError {
    fn from(e: RuntimeError) -> Self {
        match e {
            RuntimeError::CpuBudgetExceeded
            | RuntimeError::HeapExhausted
            | RuntimeError::Poisoned => Self::Limit,
            RuntimeError::Js(e) => Self::Js(e),
        }
    }
}

#[async_trait::async_trait]
pub trait SandboxRuntime: Send + Sync {
    /// Runs `job` on a thread of its own and stops its engine before returning, whatever the outcome.
    async fn run(&self, job: SandboxJob) -> Result<Message, SandboxError>;
}

/// The QuickJS sandbox: each job gets a new [`RuntimeHandle`] on a thread named
/// `pidroid-sandbox`.
#[cfg(feature = "engine")]
#[derive(Debug, Default, Clone, Copy)]
pub struct QuickJsSandbox;

#[cfg(feature = "engine")]
#[async_trait::async_trait]
impl SandboxRuntime for QuickJsSandbox {
    async fn run(&self, job: SandboxJob) -> Result<Message, SandboxError> {
        let SandboxJob {
            host,
            modules,
            bundle,
            module,
            export,
            args,
            limits,
        } = job;
        // Leaked once per bundle (not per job): the runtime keeps pointing into the bytes.
        let leaked = match &bundle {
            Some(b) => Some(b.leaked()?),
            None => None,
        };
        let modules: Arc<dyn ModuleSource> = match &bundle {
            Some(b) => Arc::new(AgentChunks::with_bundle(modules, b)?),
            None => modules,
        };
        let source = modules.clone();
        // `spawn_named` blocks until the engine is set up.
        let rt = tokio::task::spawn_blocking(move || {
            RuntimeHandle::spawn_named("pidroid-sandbox", limits.runtime, host, source)
        })
        .await
        .map_err(|e| SandboxError::Start(e.to_string()))?
        .map_err(|e| SandboxError::Start(e.to_string()))?;
        let work = async {
            if let Some(leaked) = leaked {
                rt.load_static_bytecode(AGENT_MODULE, leaked.entry, Trust::Bundled)
                    .await?;
            }
            let load = std::panic::AssertUnwindSafe(|| modules.load(&module));
            let code = std::panic::catch_unwind(load)
                .unwrap_or_else(|_| Err("module source failed".to_string()))
                .map_err(SandboxError::Js)?;
            rt.load_code(&module, code, Trust::Untrusted).await?;
            Ok(rt.call(&module, &export, args).await?)
        };
        let res = match tokio::time::timeout(limits.wall, work).await {
            // The engine is the job's alone: a refused allocation is the job reaching its cap,
            // even when its JS caught the error (a test runner catches every case's).
            Ok(Ok(_)) if rt.heap_refused() => Err(SandboxError::Limit),
            Ok(res) => res,
            Err(_) => Err(SandboxError::TimedOut(limits.wall.as_secs())),
        };
        rt.shutdown().await;
        res
    }
}
