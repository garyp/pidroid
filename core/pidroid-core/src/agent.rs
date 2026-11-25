//! The headless agent: one runtime running the Pi harness bundle (`runtime-js/dist/agent.mjs`),
//! with egress to Anthropic and SQLite storage under a data directory.
//!
//! The API key stays in Rust: JS sees only the `pidroid-secret:anthropic` placeholder, which
//! [`Egress`] swaps for the key in the `x-api-key` header of requests to Anthropic.
//!
//! A runtime that hits a limit is poisoned for good, so the agent replaces it: after any
//! limit or `Poisoned` result it stops the runtime, closes the old SQLite connections (rolling
//! back any open transaction) and egress (aborting in-flight requests), builds fresh ones over
//! the same data directory and boots again, which recovers the interrupted work as a process
//! restart would. Calls that were in flight get [`AgentError::RuntimeRestarted`].
//!
//! The agent's [`DataDir`] (and with it the directory's lock) stays open while the agent or
//! any [`SqliteHost`] over it lives: every storage owner holds an `Arc` of it, so the lock is
//! released only once the last connection owner is gone (after [`Agent::close`], a drop or a
//! failed start), never while an old runtime can still write.
//!
//! The agent opens the trusted [`PolicyStore`] (`policy/policy.db`) once at start; storage and
//! egress of every runtime record their audit events there.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::broker::capability::Defaults;
use crate::broker::{Broker, GrantAdmin, SystemClock};
use crate::datadir::{DataDir, DataDirError};
use crate::egress::{is_loopback_origin, Egress, EgressConfig, SecretBinding};
use crate::policy::{PolicyError, PolicyStore};
use crate::runtime::{
    AgentRuntime, CpuAccount, HostTable, QuickJsFactory, RuntimeError, RuntimeFactory,
    RuntimeLimits, Trust,
};
use crate::storage::SqliteHost;
use crate::vfs::Vfs;

/// The agent bundle, embedded at build time (`build.rs` checks it exists).
pub const BUNDLE: &str = include_str!(env!("PIDROID_AGENT_BUNDLE"));

/// Origin of the Anthropic API, the only origin the agent may reach.
pub const ANTHROPIC_ORIGIN: &str = "https://api.anthropic.com";
/// Model of the root conversation.
pub const MODEL_ID: &str = "claude-haiku-5-5";
/// The configured model provider (`model:<provider>` is allowed for it only).
pub const PROVIDER: &str = "anthropic";
/// Durable's database, opened by the SQLite facade in [`DataDir::db_dir`].
pub const HARNESS_DB: &str = "harness.db";

const MODULE: &str = "agent";
/// Longest wait for a discarded runtime's thread (and with it its host functions) to exit.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest wait for a fresh runtime to load the bundle and boot the harness.
const BOOT_TIMEOUT: Duration = Duration::from_secs(60);

pub struct AgentConfig {
    /// The agent's data directory (see [`DataDir`]); locked while the agent runs.
    pub data_dir: PathBuf,
    /// Anthropic API key; never enters JS.
    pub api_key: String,
    /// Test-only: where requests to [`ANTHROPIC_ORIGIN`] really go. Needs the `test-hooks`
    /// feature; without it `start` fails with [`AgentError::OriginRewriteUnsupported`].
    pub anthropic_origin_rewrite: Option<String>,
    pub limits: RuntimeLimits,
    /// Base delay of the harness's retry backoff in ms. `None` keeps Durable's default; tests set
    /// a small value so retried 429/529 responses do not slow them down.
    pub retry_base_delay_ms: Option<u32>,
    /// Makes the agent's runtimes (one at start, one after each discard).
    pub runtime_factory: Arc<dyn RuntimeFactory>,
}

impl AgentConfig {
    /// A config with the defaults: no origin rewrite, default limits, Durable's retry backoff
    /// and QuickJS runtimes.
    pub fn new(data_dir: PathBuf, api_key: String) -> Self {
        Self {
            data_dir,
            api_key,
            anthropic_origin_rewrite: None,
            limits: RuntimeLimits::default(),
            retry_base_delay_ms: None,
            runtime_factory: Arc::new(QuickJsFactory),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("no Anthropic API key")]
    MissingApiKey,
    /// An origin rewrite was asked for, but this build lacks the `test-hooks` feature, so the
    /// request would silently go to the real origin instead.
    #[error("origin rewrites need a build with the test-hooks feature")]
    OriginRewriteUnsupported,
    /// The origin rewrite target is not loopback (`127.0.0.1`, `::1` or `localhost`); the
    /// real key would be sent there.
    #[error("origin rewrite target must be loopback (127.0.0.1, ::1 or localhost): {0}")]
    OriginRewriteNotLoopback(String),
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
    /// The runtime was discarded and a fresh one booted while this call was in flight.
    /// Interrupted work is recovered; call [`Agent::resume`] to finish it.
    #[error("the runtime was restarted while this call was in flight")]
    RuntimeRestarted,
    /// A discarded runtime could not be replaced; the next call tries again.
    #[error("runtime restart failed: {0}")]
    RestartFailed(String),
    #[error("unexpected result from the runtime: {0}")]
    BadResult(String),
    /// Another agent (in this process or another) has the data directory open.
    #[error("data directory is locked")]
    DataDirLocked,
    #[error("io: {0}")]
    Io(String),
    /// `policy.db` could not be opened.
    #[error(transparent)]
    Policy(#[from] PolicyError),
    /// [`Agent::close`]: the harness did not close in time.
    #[error("close timed out: {0}")]
    CloseTimeout(String),
}

impl From<DataDirError> for AgentError {
    fn from(e: DataDirError) -> Self {
        match e {
            DataDirError::Locked => Self::DataDirLocked,
            DataDirError::Io(e) => Self::Io(e),
        }
    }
}

/// What [`Agent`] needs to build its parts again.
struct Settings {
    /// The open data directory. Each [`SqliteHost`] holds a clone too, so its lock outlives
    /// the agent until the last storage owner (an old runtime's host functions) is gone.
    /// The trusted policy store; the audit sink of every runtime's storage and egress.
    /// Declared before `data_dir`, so it closes before the lock can be released.
    policy: Arc<PolicyStore>,
    /// The capability broker over `policy`; shared by every runtime's host functions.
    broker: Arc<Broker>,
    data_dir: Arc<DataDir>,
    api_key: String,
    anthropic_origin_rewrite: Option<String>,
    limits: RuntimeLimits,
    retry_base_delay_ms: Option<u32>,
    runtime_factory: Arc<dyn RuntimeFactory>,
}

/// One runtime and the host services it uses.
struct Parts {
    rt: Arc<dyn AgentRuntime>,
    /// The host functions `rt` was spawned with (emptied by [`close_parts`], since they own
    /// `sqlite` and `egress`).
    host: HostTable,
    /// `None` once closed by a restart that then failed.
    sqlite: Option<Arc<SqliteHost>>,
    egress: Option<Arc<Egress>>,
    /// Bumped by every restart, so concurrent failures restart only once.
    generation: u64,
    /// How long the restart that built these parts took (from poison to booted).
    restart_took: Option<Duration>,
}

/// A booted harness with a root conversation on [`MODEL_ID`].
pub struct Agent {
    settings: Arc<Settings>,
    /// In an `Arc` so a restart task can own the write guard (see [`Agent::restart`]).
    parts: Arc<RwLock<Parts>>,
}

impl Agent {
    /// Starts the runtime, loads the bundle and boots the harness (which recovers any work
    /// interrupted in an earlier process).
    pub async fn start(cfg: AgentConfig) -> Result<Self, AgentError> {
        if cfg.api_key.trim().is_empty() {
            return Err(AgentError::MissingApiKey);
        }
        if cfg.anthropic_origin_rewrite.is_some() && !cfg!(feature = "test-hooks") {
            return Err(AgentError::OriginRewriteUnsupported);
        }
        if let Some(to) = &cfg.anthropic_origin_rewrite {
            if !is_loopback_origin(to) {
                return Err(AgentError::OriginRewriteNotLoopback(to.clone()));
            }
        }
        let data_dir = Arc::new(DataDir::open(cfg.data_dir)?);
        let policy = PolicyStore::open(&data_dir.policy_db())?;
        let defaults = Defaults {
            model_providers: vec![PROVIDER.into()],
            ..Defaults::default()
        };
        let broker = Broker::new(policy.clone(), defaults, Arc::new(SystemClock));
        let settings = Settings {
            policy,
            broker,
            data_dir,
            api_key: cfg.api_key,
            anthropic_origin_rewrite: cfg.anthropic_origin_rewrite,
            limits: cfg.limits,
            retry_base_delay_ms: cfg.retry_base_delay_ms,
            runtime_factory: cfg.runtime_factory,
        };
        let parts = build_parts(&settings, 0).await?;
        Ok(Self {
            settings: Arc::new(settings),
            parts: Arc::new(RwLock::new(parts)),
        })
    }

    /// Grant management for the trusted UI (spec §7.3: changing grants is core-only).
    pub fn grants(&self) -> GrantAdmin {
        self.settings.broker.admin()
    }

    /// Submits user input (idempotent per `request_id`) and waits until it is answered.
    pub async fn submit(&self, text: &str, request_id: &str) -> Result<(), AgentError> {
        self.call("submit", json!([text, request_id])).await?;
        Ok(())
    }

    /// Resumes scheduling and waits until the harness is idle.
    pub async fn resume(&self) -> Result<(), AgentError> {
        self.call("resume", json!([])).await?;
        Ok(())
    }

    /// `(role, text)` of each user entry and each non-aborted, non-error assistant entry.
    pub async fn transcript(&self) -> Result<Vec<(String, String)>, AgentError> {
        let v = self.call("transcript", json!([])).await?;
        let bad = || AgentError::BadResult(format!("transcript: {v}"));
        v.as_array()
            .ok_or_else(bad)?
            .iter()
            .map(|e| match (e["role"].as_str(), e["text"].as_str()) {
                (Some(r), Some(t)) => Ok((r.to_string(), t.to_string())),
                _ => Err(bad()),
            })
            .collect()
    }

    /// How often the work interrupted in an earlier process was cut off: the highest `restarts`
    /// among the task records recovered by `boot` (read from storage right after
    /// `Harness.open`, before anything is scheduled), the live task records now, and the
    /// `task_interrupted` reports since boot (tasks ended for crashes). Read it before
    /// [`Agent::resume`]: Durable clears a task's count once it progresses.
    pub async fn restart_count(&self) -> Result<u32, AgentError> {
        let v = self.call("restartCount", json!([])).await?;
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| AgentError::BadResult(format!("restartCount: {v}")))
    }

    /// Closes the agent: closes the harness and its storage in JS, stops the runtime, closes
    /// the host services (rolling back any open transaction, aborting in-flight requests),
    /// then releases the data directory. On `Ok` another agent can open it at once.
    ///
    /// Waits for a runtime restart in progress first. A runtime already discarded (poisoned,
    /// or closed by a failed restart) has no harness left to close. Every step runs even when
    /// an earlier one fails, and the first failure is returned; storage still in use then
    /// keeps the directory locked until its last owner is gone.
    pub async fn close(self) -> Result<(), AgentError> {
        let mut p = self.parts.write().await;
        let closed = if p.sqlite.is_none() {
            Ok(())
        } else {
            match tokio::time::timeout(
                SHUTDOWN_TIMEOUT,
                p.rt.call(MODULE, "close", "[]".to_string()),
            )
            .await
            {
                Ok(Ok(_) | Err(RuntimeError::Poisoned)) => Ok(()),
                Ok(Err(e)) => Err(e.into()),
                Err(_) => Err(AgentError::CloseTimeout(format!(
                    "harness did not close within {SHUTDOWN_TIMEOUT:?}"
                ))),
            }
        };
        let parts_closed = close_parts(&mut p).await;
        drop(p);
        // Dropping `self` drops the settings' `DataDir`; with storage closed it was the last.
        drop(self);
        closed.and(parts_closed)
    }

    /// Test-only: runs `body` as the body of an `async function` in a fresh module (loaded
    /// [`Trust::Untrusted`]) on the live runtime and returns its boundary-encoded result.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_eval(&self, body: &str) -> Result<String, AgentError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "pidroid-debug-eval-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let source = format!("export async function run() {{\n{body}\n}}\n");
        self.with_runtime(|rt| async move {
            rt.load_module(&name, source, Trust::Untrusted).await?;
            rt.call(&name, "run", "[]".to_string()).await
        })
        .await
    }

    /// Test-only: calls host function `name` of the current runtime's table with `args_json`,
    /// as JS would; `Err` carries the message JS would see (`"<Code>: <detail>"`).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_host_call(&self, name: &str, args_json: &str) -> Result<String, String> {
        // Held for the call, so a restart cannot close this storage under it.
        let p = self.parts.read().await;
        match p.host.get(name) {
            Some(f) => f(args_json.to_string()).await,
            None => Err(format!("no host function {name}")),
        }
    }

    /// Test-only: a clone of host function `name` of the current runtime. While it lives, the
    /// storage or egress it belongs to (and, for `sql_*`, the data-directory lock) stays open.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_host_fn(&self, name: &str) -> Option<crate::runtime::HostFn> {
        self.parts.read().await.host.get(name).cloned()
    }

    /// Test-only: loads ES module `source` as `name` ([`Trust::Untrusted`]) on the live runtime.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_load_module(&self, name: &str, source: &str) -> Result<(), AgentError> {
        let source = source.to_string();
        self.with_runtime(|rt| async move { rt.load_module(name, source, Trust::Untrusted).await })
            .await
    }

    /// Test-only: calls export `export` of module `module` with the boundary-encoded argument
    /// array `args_json`, and returns the boundary-encoded result.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_call(
        &self,
        module: &str,
        export: &str,
        args_json: &str,
    ) -> Result<String, AgentError> {
        let args = args_json.to_string();
        self.with_runtime(|rt| async move { rt.call(module, export, args).await })
            .await
    }

    /// Test-only: discards the runtime by tripping its CPU budget (`while (true) {}`) and
    /// waits until a fresh one has booted. Returns the time from the trip to the reboot
    /// completing. Calls in flight get [`AgentError::RuntimeRestarted`].
    #[cfg(feature = "test-hooks")]
    pub async fn debug_poison_runtime(&self) -> Result<Duration, AgentError> {
        let res = self
            .with_runtime(|rt| async move {
                rt.load_module(
                    "pidroid-debug-poison",
                    "while (true) {}".to_string(),
                    Trust::Untrusted,
                )
                .await
            })
            .await;
        match res {
            Err(AgentError::Runtime(RuntimeError::CpuBudgetExceeded)) => {
                Ok(self.parts.read().await.last_restart_took())
            }
            Ok(()) => Err(AgentError::BadResult("busy loop returned".into())),
            Err(e) => Err(e),
        }
    }

    async fn call(&self, export: &str, args: Value) -> Result<Value, AgentError> {
        let args = args.to_string();
        let out = self
            .with_runtime(|rt| async move { rt.call(MODULE, export, args).await })
            .await?;
        serde_json::from_str(&out).map_err(|e| AgentError::BadResult(format!("{export}: {e}")))
    }

    /// Runs `op` on the current runtime. If the runtime turns out poisoned (or `op` poisons
    /// it), replaces it: the call that hit the limit gets that error, any other gets
    /// [`AgentError::RuntimeRestarted`].
    async fn with_runtime<T, F, Fut>(&self, op: F) -> Result<T, AgentError>
    where
        F: FnOnce(Arc<dyn AgentRuntime>) -> Fut,
        Fut: Future<Output = Result<T, RuntimeError>>,
    {
        // Not holding the lock while `op` runs: a restart must not wait for in-flight calls
        // (it is what ends them).
        let (rt, generation) = {
            let p = self.parts.read().await;
            (p.rt.clone(), p.generation)
        };
        match op(rt).await {
            Err(
                e @ (RuntimeError::Poisoned
                | RuntimeError::CpuBudgetExceeded
                | RuntimeError::HeapExhausted),
            ) => {
                self.restart(generation).await?;
                Err(match e {
                    RuntimeError::Poisoned => AgentError::RuntimeRestarted,
                    e => e.into(),
                })
            }
            res => Ok(res?),
        }
    }

    /// Replaces the parts of `generation` (unless another caller already did): stops the old
    /// runtime, closes its storage and egress, then builds and boots new ones.
    ///
    /// The work runs in its own task, which holds the write lock throughout, so it always
    /// finishes (or cleans up) even if the caller is dropped midway; otherwise a half-built
    /// runtime could be left running over the database while the next caller opens another.
    async fn restart(&self, generation: u64) -> Result<(), AgentError> {
        let mut p = self.parts.clone().write_owned().await;
        if p.generation != generation {
            return Ok(());
        }
        let settings = self.settings.clone();
        let task = tokio::spawn(async move {
            let res = rebuild(&mut p, &settings, generation).await;
            // Settings first: once the write lock is released, `close` may find itself the
            // last owner of the data directory.
            drop(settings);
            drop(p);
            res
        });
        task.await
            .map_err(|e| AgentError::RestartFailed(format!("restart task failed: {e}")))?
    }
}

/// Closes `p` and replaces it with freshly built and booted parts.
async fn rebuild(p: &mut Parts, settings: &Settings, generation: u64) -> Result<(), AgentError> {
    let t0 = Instant::now();
    log::warn!(target: "pidroid::agent", "runtime poisoned; restarting it");
    close_parts(p).await?;
    let mut fresh = build_parts(settings, generation + 1)
        .await
        .map_err(|e| match e {
            e @ AgentError::RestartFailed(_) => e,
            e => AgentError::RestartFailed(e.to_string()),
        })?;
    fresh.restart_took = Some(t0.elapsed());
    log::warn!(target: "pidroid::agent", "runtime restarted in {:?}", t0.elapsed());
    *p = fresh;
    Ok(())
}

impl Parts {
    #[cfg(feature = "test-hooks")]
    fn last_restart_took(&self) -> Duration {
        self.restart_took.unwrap_or_default()
    }
}

/// Builds egress, storage and a runtime over `settings.data_dir`, loads the bundle and boots
/// the harness (which recovers any work interrupted earlier).
async fn build_parts(settings: &Settings, generation: u64) -> Result<Parts, AgentError> {
    let binding = SecretBinding {
        name: "anthropic".into(),
        origins: vec![ANTHROPIC_ORIGIN.into()],
        header: "x-api-key".into(),
        prefix: String::new(),
        provider: Some("anthropic".into()),
    };
    let egress = Arc::new(Egress::new(EgressConfig {
        allowed_origins: vec![ANTHROPIC_ORIGIN.into()],
        bindings: vec![(binding, settings.api_key.clone())],
        origin_rewrites: settings
            .anthropic_origin_rewrite
            .clone()
            .map(|to| vec![(ANTHROPIC_ORIGIN.to_string(), to)])
            .unwrap_or_default(),
        ..EgressConfig::new(settings.policy.clone())
    }));
    // Each runtime gets a fresh budget, shared with its storage's blocking closures.
    let cpu = CpuAccount::new(&settings.limits);
    let sqlite = Arc::new(SqliteHost::in_data_dir(
        settings.data_dir.clone(),
        cpu.clone(),
        settings.policy.clone(),
    ));
    let vfs = Vfs::in_data_dir(
        settings.data_dir.clone(),
        settings.broker.clone(),
        cpu.clone(),
    );
    let mut host = egress.clone().host_fns();
    host.extend(sqlite.clone().host_fns());
    host.extend(vfs.host_fns());

    // `spawn` blocks until the runtime thread is up.
    let limits = settings.limits;
    let retry_base_delay_ms = settings.retry_base_delay_ms;
    let factory = settings.runtime_factory.clone();
    let table = host.clone();
    let rt = tokio::task::spawn_blocking(move || factory.spawn(limits, table, cpu))
        .await
        .map_err(|e| RuntimeError::Js(format!("runtime start panicked: {e}")))??;
    let mut parts = Parts {
        rt,
        host,
        sqlite: Some(sqlite),
        egress: Some(egress),
        generation,
        restart_took: None,
    };
    let rt = parts.rt.clone();
    let booted = tokio::time::timeout(BOOT_TIMEOUT, async move {
        rt.load_module(MODULE, BUNDLE.to_string(), Trust::Bundled)
            .await?;
        let mut cfg = json!({ "dbName": HARNESS_DB, "modelId": MODEL_ID });
        if let Some(ms) = retry_base_delay_ms {
            cfg["retryBaseDelayMs"] = json!(ms);
        }
        let args = json!([cfg]).to_string();
        rt.call(MODULE, "boot", args).await?;
        Ok::<_, AgentError>(())
    })
    .await
    .unwrap_or_else(|_| {
        Err(AgentError::RestartFailed(format!(
            "boot did not finish within {BOOT_TIMEOUT:?}"
        )))
    });
    if let Err(e) = booted {
        // Close what was opened, so a retry does not race these connections.
        let _ = close_parts(&mut parts).await;
        return Err(e);
    }
    Ok(parts)
}

/// Stops the runtime and waits until its storage and egress are closed: open transactions
/// rolled back, in-flight requests aborted, connections closed. Fails if they stay in use.
async fn close_parts(p: &mut Parts) -> Result<(), AgentError> {
    tokio::time::timeout(SHUTDOWN_TIMEOUT, p.rt.shutdown())
        .await
        .map_err(|_| {
            AgentError::RestartFailed(format!(
                "runtime thread did not exit within {SHUTDOWN_TIMEOUT:?}"
            ))
        })?;
    // The runtime has exited, so its host functions are gone; this copy of them is the only
    // other owner of storage and egress.
    p.host.clear();
    if let Some(sqlite) = p.sqlite.take() {
        match Arc::try_unwrap(sqlite) {
            // Dropping it closes every connection (SQLite rolls back an open transaction).
            Ok(sqlite) => drop(sqlite),
            Err(sqlite) => {
                p.sqlite = Some(sqlite);
                return Err(AgentError::RestartFailed("storage is still in use".into()));
            }
        }
    }
    if let Some(egress) = p.egress.take() {
        match Arc::try_unwrap(egress) {
            Ok(egress) => {
                tokio::time::timeout(
                    SHUTDOWN_TIMEOUT,
                    tokio::task::spawn_blocking(move || egress.shutdown()),
                )
                .await
                .map_err(|_| {
                    AgentError::RestartFailed(format!(
                        "egress did not stop within {SHUTDOWN_TIMEOUT:?}"
                    ))
                })?
                .map_err(|e| AgentError::RestartFailed(format!("egress shutdown: {e}")))?;
            }
            Err(egress) => {
                p.egress = Some(egress);
                return Err(AgentError::RestartFailed("egress is still in use".into()));
            }
        }
    }
    Ok(())
}

#[cfg(all(test, not(feature = "test-hooks")))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn origin_rewrite_refused_without_test_hooks() {
        let dir = std::env::temp_dir().join("pidroid-agent-no-test-hooks");
        let mut cfg = AgentConfig::new(dir, "test-key".into());
        cfg.anthropic_origin_rewrite = Some("http://127.0.0.1:9".into());
        let res = Agent::start(cfg).await;
        assert!(
            matches!(res, Err(AgentError::OriginRewriteUnsupported)),
            "{:?}",
            res.err()
        );
    }
}
