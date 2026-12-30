//! An extension's tests (spec §7.8; plan 2b Task 5): its `pidroid.test` file runs in a fresh
//! [`SandboxRuntime`] job with an empty host table and the built bundle loaded as `agent`, so
//! the Pi Durable under test is the one extensions run on. The test imports `vitest` (the
//! bundle's vitest-shaped runner), pi-ai's `providers/faux`, the 2a import map, and
//! `pidroid:*` mocks shared with the extension's own code ([`ExtModules::sandbox`]).
//!
//! Upstream has no in-QuickJS runner; the reference suite tests the extension the way
//! pi-durable's examples do: `Harness.open(new MemoryStorage(), { models, registry }, context)`
//! with the faux provider (pi-durable README "Quick Start", `test/examples/16-coding-tools.ts`;
//! pi-ai README "Faux Provider for Tests").

use std::sync::Arc;
use std::time::Instant;

use serde::Deserialize;

use super::loader::{prepare, ExtModules, Prepared};
use super::{Snapshot, TranspileCache, TranspileError};
use crate::runtime::{
    BundleCode, HostTable, Message, SandboxError, SandboxJob, SandboxLimits, SandboxRuntime,
};

/// Most bytes of `runTests()`'s JSON report Rust parses; a larger one is refused.
pub const MAX_REPORT_BYTES: usize = 1 << 20;
/// Most names kept in each of [`TestReport::passed`] and [`TestReport::failed`]; the counts
/// cover all cases.
pub const MAX_REPORT_ENTRIES: usize = 50;

/// The outcome of a run that happened. Names and errors are the extension's text, cleaned
/// ([`crate::agent::ext_error_text`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestReport {
    /// Full names of the cases that passed (`describe > it`), in run order: the first
    /// [`MAX_REPORT_ENTRIES`].
    pub passed: Vec<String>,
    /// `(name, error)` of the cases that failed, in run order: the first [`MAX_REPORT_ENTRIES`].
    pub failed: Vec<(String, String)>,
    /// How many cases passed and failed, all of them.
    pub passed_count: usize,
    pub failed_count: usize,
    /// How long the run took (transpile and sandbox), in ms.
    pub ms: u64,
}

impl TestReport {
    /// Whether no case failed and at least one passed.
    pub fn ok(&self) -> bool {
        self.failed_count == 0 && self.passed_count > 0
    }

    /// The card's `tests` line for a passing report: `passed: 3 tests in 1.2 s`.
    pub fn card_text(&self) -> String {
        let n = self.passed_count;
        let tests = if n == 1 { "test" } else { "tests" };
        format!("passed: {n} {tests} in {:.1} s", self.ms as f64 / 1000.0)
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
    /// `its tests failed to load: <e>` where the converter timed out or crashed on one of its
    /// files twice in a row ([`TranspileError::FailedTwice`]): [`Failed`](Self::Failed) for a
    /// proposal, [`Unavailable`](Self::Unavailable) for a re-test (fix wave M4).
    #[error("{0}")]
    ConverterFailed(String),
}

/// `its tests failed to load: <e>`, cleaned.
fn load_error_text(e: &str) -> String {
    format!(
        "its tests failed to load: {}",
        crate::agent::ext_error_text(e.strip_prefix("Error: ").unwrap_or(e))
    )
}

/// [`TestError::Failed`] with [`load_error_text`].
fn failed_to_load(e: &str) -> TestError {
    TestError::Failed(load_error_text(e))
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
    /// The agent bundle every run loads as `agent` (the core's bytecode of PiDroid's JS).
    bundle: std::sync::RwLock<Arc<BundleCode>>,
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
    /// wall is the 30 s cap of one run); each run loads `bundle` as the agent bundle.
    pub fn new(
        sandbox: Arc<dyn SandboxRuntime>,
        cache: Arc<TranspileCache>,
        bundle: Arc<BundleCode>,
    ) -> Self {
        Self {
            sandbox,
            cache,
            bundle: std::sync::RwLock::new(bundle),
            one: tokio::sync::Semaphore::new(1),
            limits: SandboxLimits::default(),
            #[cfg(feature = "test-hooks")]
            hold: std::sync::Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            runs: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// From now on each run loads `bundle` as the agent bundle (the build changed: an install or a rollback).
    pub fn set_bundle(&self, bundle: Arc<BundleCode>) {
        *self.bundle.write().unwrap_or_else(|e| e.into_inner()) = bundle;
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
    /// (see [`TestReport::ok`]). The wall cap covers both (fix wave M1): a transpile still
    /// running at the cap is [`TestError::ConverterFailed`] (and gives up the permit; the
    /// converter's own timeout ends its call), and the sandbox gets what is left; a sandbox
    /// that runs past it is [`TestError::Failed`].
    pub async fn run(&self, snap: &Snapshot) -> Result<TestReport, TestError> {
        let _permit = self
            .one
            .acquire()
            .await
            .expect("the semaphore is never closed");
        #[cfg(feature = "test-hooks")]
        {
            let gate = self.hold.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(gate) = gate {
                gate.reached.notify_one();
                gate.release.notified().await;
            }
        }
        let start = Instant::now();
        let wall = self.limits.wall;
        let (snap, cache) = (snap.clone(), self.cache.clone());
        let preparing = tokio::task::spawn_blocking(move || {
            let m = snap.manifest().map_err(|e| failed_to_load(&e))?;
            let p = prepare(&snap, &m, &cache).map_err(|e| match e {
                TranspileError::Refused(e) => failed_to_load(&e),
                TranspileError::Unavailable { message, .. } => TestError::Unavailable(message),
                TranspileError::FailedTwice(e) => TestError::ConverterFailed(load_error_text(&e)),
            })?;
            Ok((p, m.test))
        });
        // A slow converter is transient, not the version's fault (not `too_long`).
        let (prepared, test) = tokio::time::timeout(wall, preparing)
            .await
            .map_err(|_| {
                TestError::ConverterFailed(load_error_text(&format!(
                    "preparing its files took longer than {} s",
                    wall.as_secs()
                )))
            })?
            .map_err(|e| TestError::Unavailable(format!("preparing the tests failed: {e}")))??;
        self.run_prepared(prepared, &test, start).await
    }

    /// [`ExtTests::run`] of a version as built ([`crate::ext::bundle`]).
    pub async fn run_built(&self, prepared: Prepared) -> Result<TestReport, TestError> {
        let _permit = self
            .one
            .acquire()
            .await
            .expect("the semaphore is never closed");
        let test = prepared
            .test_module()
            .ok_or_else(|| TestError::Failed("its test file registered no tests".into()))?;
        self.run_prepared(prepared, &test, Instant::now()).await
    }

    /// Runs test module `test` of `prepared` in a fresh sandbox; `start` is when the run began, for its wall cap and
    /// time. The caller holds the permit.
    async fn run_prepared(
        &self,
        prepared: Prepared,
        test: &str,
        start: Instant,
    ) -> Result<TestReport, TestError> {
        let wall = self.limits.wall;
        let too_long = || {
            TestError::Failed(format!(
                "its tests did not finish within {} s",
                wall.as_secs()
            ))
        };
        let modules = ExtModules::sandbox();
        let module = modules
            .add_test(prepared, test)
            .map_err(|e| failed_to_load(&e))?;
        let job = SandboxJob {
            host: HostTable::new(),
            modules: Arc::new(modules),
            bundle: Some(
                self.bundle
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
            module,
            export: "run".into(),
            args: Message::json("[]"),
            limits: SandboxLimits {
                wall: wall.saturating_sub(start.elapsed()),
                ..self.limits
            },
        };
        #[cfg(feature = "test-hooks")]
        self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let out = self.sandbox.run(job).await.map_err(|e| match e {
            SandboxError::Limit => {
                TestError::Failed("its tests used too much time or memory".into())
            }
            SandboxError::TimedOut(_) => too_long(),
            SandboxError::Js(e) => failed_to_load(&e),
            e @ SandboxError::Start(_) => TestError::Unavailable(e.to_string()),
        })?;
        if out.json.len() > MAX_REPORT_BYTES {
            return Err(TestError::Failed(
                "its tests reported too much output".into(),
            ));
        }
        let raw: RawReport = serde_json::from_str(&out.json)
            .map_err(|e| failed_to_load(&format!("the test run returned no report ({e})")))?;
        if raw.passed.is_empty() && raw.failed.is_empty() {
            return Err(TestError::Failed(
                "its test file registered no tests".into(),
            ));
        }
        let clean = crate::agent::ext_error_text;
        let report = TestReport {
            passed: raw
                .passed
                .iter()
                .take(MAX_REPORT_ENTRIES)
                .map(|n| clean(n))
                .collect(),
            failed: raw
                .failed
                .iter()
                .take(MAX_REPORT_ENTRIES)
                .map(|f| (clean(&f.name), clean(&f.error)))
                .collect(),
            passed_count: raw.passed.len(),
            failed_count: raw.failed.len(),
            ms: start.elapsed().as_millis() as u64,
        };
        log::info!(
            target: "pidroid::ext",
            "tests: {} passed, {} failed in {} ms",
            report.passed_count,
            report.failed_count,
            report.ms
        );
        Ok(report)
    }
}
