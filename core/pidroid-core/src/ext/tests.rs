//! An extension's tests (spec §7.8; plan 2b Task 5): its `pidroid.test` file runs in a fresh
//! [`SandboxRuntime`] job with an empty host table and the embedded bundle loaded as `agent`, so
//! the Pi Durable under test is the one extensions run on. The test imports `vitest` (the
//! bundle's vitest-shaped runner), pi-ai's `models` and `providers/faux`, the 2a import map, and
//! `pidroid:*` mocks shared with the extension's own code ([`ExtModules::sandbox`]).
//!
//! Upstream has no in-QuickJS runner; the reference suite tests the extension the way
//! pi-durable's examples do: `Harness.open(new MemoryStorage(), { models, registry }, context)`
//! with the faux provider (pi-durable README "Quick Start", `test/examples/16-coding-tools.ts`;
//! pi-ai README "Faux Provider for Tests").

use std::sync::Arc;
use std::time::Instant;

use serde::Deserialize;

use super::loader::{prepare, ExtModules};
use super::{Snapshot, TranspileCache, TranspileError};
use crate::runtime::{HostTable, Message, SandboxError, SandboxJob, SandboxLimits, SandboxRuntime};

/// The outcome of a run that happened. Names and errors are the extension's text, cleaned
/// ([`crate::agent::ext_error_text`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestReport {
    /// Full names of the cases that passed (`describe > it`), in run order.
    pub passed: Vec<String>,
    /// `(name, error)` of each case that failed, in run order.
    pub failed: Vec<(String, String)>,
    /// How long the run took (transpile and sandbox), in ms.
    pub ms: u64,
}

impl TestReport {
    /// Whether no case failed and at least one passed.
    pub fn ok(&self) -> bool {
        self.failed.is_empty() && !self.passed.is_empty()
    }

    /// The card's `tests` line: `passed: 3 tests in 1.2 s` (or `failed: 1 of 3 tests in 1.2 s`).
    pub fn card_text(&self) -> String {
        let n = self.passed.len() + self.failed.len();
        let tests = if n == 1 { "test" } else { "tests" };
        let secs = self.ms as f64 / 1000.0;
        if self.failed.is_empty() {
            format!("passed: {n} {tests} in {secs:.1} s")
        } else {
            format!("failed: {} of {n} {tests} in {secs:.1} s", self.failed.len())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TestError {
    /// The extension's own fault: `its tests failed to load: <e>` (a refused transpile, an
    /// unknown import, a throwing test file), `its tests used too much time or memory`,
    /// `its tests did not finish within <n> s`, or `its test file registered no tests`.
    #[error("{0}")]
    Failed(String),
    /// Not its fault this time (converter busy, files unreadable, the sandbox did not start):
    /// try again later.
    #[error("{0}")]
    Unavailable(String),
}

/// `its tests failed to load: <e>`, cleaned.
fn failed_to_load(e: &str) -> TestError {
    TestError::Failed(format!(
        "its tests failed to load: {}",
        crate::agent::ext_error_text(e.strip_prefix("Error: ").unwrap_or(e))
    ))
}

/// `runTests()`'s result.
#[derive(Deserialize)]
struct RawReport {
    passed: Vec<String>,
    failed: Vec<RawFailure>,
}

#[derive(Deserialize)]
struct RawFailure {
    name: String,
    error: String,
}

/// Runs extensions' tests in the sandbox, one run at a time.
pub struct ExtTests {
    sandbox: Arc<dyn SandboxRuntime>,
    cache: Arc<TranspileCache>,
    /// One permit: at most one sandbox heap beside the agent's.
    one: tokio::sync::Semaphore,
    limits: SandboxLimits,
    /// Test-only: each run waits here after taking the permit ([`ExtTests::debug_hold`]).
    #[cfg(feature = "test-hooks")]
    hold: std::sync::Mutex<Option<crate::agent::BootGate>>,
    /// Test-only: sandbox jobs started ([`ExtTests::debug_runs`]).
    #[cfg(feature = "test-hooks")]
    runs: std::sync::atomic::AtomicUsize,
}

impl ExtTests {
    /// Runs over `sandbox`, transpiling through `cache`, with [`SandboxLimits::default`] (its
    /// wall is the 30 s cap of one run).
    pub fn new(sandbox: Arc<dyn SandboxRuntime>, cache: Arc<TranspileCache>) -> Self {
        Self {
            sandbox,
            cache,
            one: tokio::sync::Semaphore::new(1),
            limits: SandboxLimits::default(),
            #[cfg(feature = "test-hooks")]
            hold: std::sync::Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            runs: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Test-only: other sandbox limits.
    #[cfg(feature = "test-hooks")]
    pub fn with_limits(mut self, limits: SandboxLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Test-only: while set, each run, once it holds the permit, notifies `reached` and waits
    /// for `release`.
    #[cfg(feature = "test-hooks")]
    pub fn debug_hold(&self, gate: Option<crate::agent::BootGate>) {
        *self.hold.lock().unwrap_or_else(|e| e.into_inner()) = gate;
    }

    /// Test-only: how many sandbox jobs this started.
    #[cfg(feature = "test-hooks")]
    pub fn debug_runs(&self) -> usize {
        self.runs.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Transpiles `snap` (on a blocking thread), then runs its `pidroid.test` entry in a fresh
    /// sandbox (empty host table, bundle loaded), one run at a time. Ok even when cases failed
    /// (see [`TestReport::ok`]).
    pub async fn run(&self, snap: &Snapshot) -> Result<TestReport, TestError> {
        let _permit = self.one.acquire().await.expect("the semaphore is never closed");
        #[cfg(feature = "test-hooks")]
        {
            let gate = self.hold.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(gate) = gate {
                gate.reached.notify_one();
                gate.release.notified().await;
            }
        }
        let start = Instant::now();
        let (snap, cache) = (snap.clone(), self.cache.clone());
        let (prepared, test) = tokio::task::spawn_blocking(move || {
            let m = snap.manifest().map_err(|e| failed_to_load(&e))?;
            let p = prepare(&snap, &m, &cache).map_err(|e| match e {
                TranspileError::Refused(e) => failed_to_load(&e),
                TranspileError::Unavailable { message, .. } => TestError::Unavailable(message),
            })?;
            Ok((p, m.test))
        })
        .await
        .map_err(|e| TestError::Unavailable(format!("preparing the tests failed: {e}")))??;
        let modules = ExtModules::sandbox();
        let module = modules
            .add_test(prepared, &test)
            .map_err(|e| failed_to_load(&e))?;
        let job = SandboxJob {
            host: HostTable::new(),
            modules: Arc::new(modules),
            load_bundle: true,
            module,
            export: "run".into(),
            args: Message::json("[]"),
            limits: self.limits,
        };
        #[cfg(feature = "test-hooks")]
        self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let out = self.sandbox.run(job).await.map_err(|e| match e {
            SandboxError::Limit => {
                TestError::Failed("its tests used too much time or memory".into())
            }
            SandboxError::TimedOut(s) => {
                TestError::Failed(format!("its tests did not finish within {s} s"))
            }
            SandboxError::Js(e) => failed_to_load(&e),
            e @ SandboxError::Start(_) => TestError::Unavailable(e.to_string()),
        })?;
        let raw: RawReport = serde_json::from_str(&out.json)
            .map_err(|e| failed_to_load(&format!("the test run returned no report ({e})")))?;
        if raw.passed.is_empty() && raw.failed.is_empty() {
            return Err(TestError::Failed("its test file registered no tests".into()));
        }
        let clean = crate::agent::ext_error_text;
        let report = TestReport {
            passed: raw.passed.iter().map(|n| clean(n)).collect(),
            failed: raw
                .failed
                .iter()
                .map(|f| (clean(&f.name), clean(&f.error)))
                .collect(),
            ms: start.elapsed().as_millis() as u64,
        };
        log::info!(
            target: "pidroid::ext",
            "tests: {} passed, {} failed in {} ms",
            report.passed.len(),
            report.failed.len(),
            report.ms
        );
        Ok(report)
    }
}
