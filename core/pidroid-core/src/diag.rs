//! Observability and storage recovery (spec §7.4, §7.11).
//!
//! Durable's `onReport` reaches Rust through the JSON-only host function `diag_report`
//! (`{report}` → `{}`), which appends the report to the `policy.db` table `reports`, a ring of
//! the newest [`REPORT_RING`] rows.
//!
//! A `storage_failed` report means Durable's session failed and closed. [`Diag`] then counts a
//! recovery attempt and wakes the [`Agent`](crate::agent::Agent)'s recovery task, which waits the
//! attempt's backoff and rebuilds the agent's parts. A boot that completes makes the state
//! [`AgentState::Running`] again; a boot that fails counts as the next attempt. The count resets
//! only on the first successful commit to the watched database (Durable's) while `Running`, so a
//! boot that commits nothing does not reset it. A storage failure once [`STORAGE_ATTEMPTS`]
//! attempts are spent makes the state [`AgentState::Terminal`] for good, with one
//! `StorageTerminal` notice.
//!
//! Any JS in the runtime can call `diag_report`, so untrusted JS can force storage recoveries
//! (and so restarts); that is acceptable, since it can already make `harness.db` fail.

use std::collections::HashMap;
#[cfg(feature = "test-hooks")]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::{watch, Notify};

use crate::policy::{NoticeKind, PolicyError, PolicyStore};
use crate::runtime::{json_host_fn, HostFn};

/// Recovery attempts before the agent is [`AgentState::Terminal`].
pub const STORAGE_ATTEMPTS: u8 = 3;
/// Rows kept in the `reports` ring.
pub const REPORT_RING: i64 = 10_000;
/// Longest `error` text of a stored report, in bytes (longer ones are cut).
pub const REPORT_ERROR_MAX: usize = 4 * 1024;
/// Longest stored report, serialized, in bytes: a larger one is stored as its `kind` and the
/// start of its `error` only, marked `"truncated": true`.
pub const REPORT_MAX: usize = 8 * 1024;
/// Longest `kind` of a stored report, in bytes.
const REPORT_KIND_MAX: usize = 64;

/// Where the agent's storage stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentState {
    Running,
    /// Storage failed; recovery attempt `attempt` (1-based) is waiting its backoff or booting.
    Recovering {
        attempt: u8,
    },
    /// Storage could not be recovered; every call fails with
    /// [`AgentError::Terminal`](crate::agent::AgentError::Terminal) until a new agent starts.
    Terminal(String),
}

#[derive(Debug, Clone)]
struct Status {
    state: AgentState,
    /// Recovery attempts since the count last reset.
    attempts: u8,
}

/// The report ring, the agent's [`AgentState`] and the storage-commit observer.
pub struct Diag {
    policy: Arc<PolicyStore>,
    /// The database whose commits count (Durable's).
    watched_db: String,
    status: watch::Sender<Status>,
    /// Woken when an attempt is due.
    wake: Notify,
    /// A `storage_failed` report arrived during the current recovery attempt: its boot failed
    /// even if the boot call itself resolved.
    failed_in_recovery: AtomicBool,
    /// Storage faults seen, ever: failed commits to the watched database, and a boot's own storage errors.
    storage_faults: AtomicU32,
    /// Test hook: commits to the watched database still to fail (`u32::MAX`: all).
    #[cfg(feature = "test-hooks")]
    fail_commits: AtomicU32,
    /// Test hook: injected failures also hit a recovery boot's commits.
    #[cfg(feature = "test-hooks")]
    fail_in_recovery: AtomicBool,
}

impl Diag {
    pub fn new(policy: Arc<PolicyStore>, watched_db: &str) -> Arc<Self> {
        Arc::new(Self {
            policy,
            watched_db: watched_db.to_string(),
            status: watch::Sender::new(Status {
                state: AgentState::Running,
                attempts: 0,
            }),
            wake: Notify::new(),
            failed_in_recovery: AtomicBool::new(false),
            storage_faults: AtomicU32::new(0),
            #[cfg(feature = "test-hooks")]
            fail_commits: AtomicU32::new(0),
            #[cfg(feature = "test-hooks")]
            fail_in_recovery: AtomicBool::new(false),
        })
    }

    /// `diag_report`.
    pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn> {
        let f = json_host_fn(move |json: String| {
            let diag = self.clone();
            async move {
                let args: Value = serde_json::from_str(&json)
                    .map_err(|e| format!("BadHandle: bad diag_report arguments: {e}"))?;
                let report = args
                    .get("report")
                    .filter(|r| r.is_object())
                    .ok_or("BadHandle: diag_report needs a report object")?;
                diag.report(report).map_err(|e| format!("SqlError: {e}"))?;
                Ok("{}".to_string())
            }
        });
        HashMap::from([("diag_report".to_string(), f)])
    }

    /// Stores `report` (its `error` cut to [`REPORT_ERROR_MAX`] bytes, the whole capped at
    /// [`REPORT_MAX`]); a `storage_failed` one starts recovery.
    pub fn report(&self, report: &Value) -> Result<(), PolicyError> {
        let mut report = report.clone();
        if let Some(Value::String(error)) = report.get_mut("error") {
            error.truncate(error.floor_char_boundary(REPORT_ERROR_MAX));
        }
        let mut kind = report["kind"].as_str().unwrap_or("unknown").to_string();
        kind.truncate(kind.floor_char_boundary(REPORT_KIND_MAX));
        if let Some(o) = report.as_object_mut() {
            o.insert("kind".into(), json!(kind));
        }
        if report.to_string().len() > REPORT_MAX {
            // Escaping can grow a string up to 6 times, so 1 KiB of error always fits.
            let mut error = report["error"].as_str().unwrap_or_default().to_string();
            error.truncate(error.floor_char_boundary(REPORT_MAX / 8));
            report = json!({"kind": kind, "error": error, "truncated": true});
        }
        let kind = kind.as_str();
        let stored = self.policy.add_report(kind, &report);
        if kind == "storage_failed" {
            let reason = report["error"].as_str().unwrap_or("storage failed");
            self.failed(false, reason);
        }
        stored
    }

    /// The newest `limit` reports, newest first.
    pub fn reports(&self, limit: usize) -> Result<Vec<Value>, PolicyError> {
        self.policy.reports(limit)
    }

    pub fn state(&self) -> AgentState {
        self.status.borrow().state.clone()
    }

    /// Recovery attempts since the count last reset.
    pub fn attempts(&self) -> u8 {
        self.status.borrow().attempts
    }

    /// Waits until the state is not [`AgentState::Recovering`] and returns it.
    pub async fn settled(&self) -> AgentState {
        let mut rx = self.status.subscribe();
        let status = rx
            .wait_for(|s| !matches!(s.state, AgentState::Recovering { .. }))
            .await
            .map(|s| s.state.clone());
        // The sender lives in `self`, so the channel cannot close while we wait.
        status.unwrap_or(AgentState::Running)
    }

    /// Waits until a recovery attempt is due and returns it (1-based).
    pub(crate) async fn attempt_due(&self) -> u8 {
        loop {
            // Registered before the check, so a wake between the two is not lost.
            let woken = self.wake.notified();
            if let AgentState::Recovering { attempt } = self.state() {
                return attempt;
            }
            woken.await;
        }
    }

    /// A recovery attempt's boot is starting: reports from here on belong to it.
    pub(crate) fn boot_started(&self) {
        self.failed_in_recovery.store(false, Ordering::Relaxed);
    }

    /// A recovery boot completed. If storage failed during it, it counts as a failed boot.
    pub(crate) fn booted(&self) {
        if self.failed_in_recovery.swap(false, Ordering::Relaxed) {
            self.failed(true, "storage failed during the recovery boot");
            return;
        }
        self.status.send_if_modified(|s| {
            let recovering = matches!(s.state, AgentState::Recovering { .. });
            if recovering {
                s.state = AgentState::Running;
            }
            recovering
        });
    }

    /// A recovery boot failed: the next attempt is due, or the agent is terminal.
    pub(crate) fn boot_failed(&self, reason: &str) {
        self.failed_in_recovery.store(false, Ordering::Relaxed);
        self.failed(true, reason);
    }

    /// Storage failed while `Running` (`in_recovery` false), or a recovery boot failed
    /// (`in_recovery` true). A report while `Recovering` marks the boot under way as failed
    /// (see [`Diag::booted`]); anything else is ignored.
    fn failed(&self, in_recovery: bool, reason: &str) {
        if !in_recovery && matches!(self.state(), AgentState::Recovering { .. }) {
            self.failed_in_recovery.store(true, Ordering::Relaxed);
            return;
        }
        let mut terminal = false;
        self.status.send_if_modified(|s| {
            let applies = match s.state {
                AgentState::Running => !in_recovery,
                AgentState::Recovering { .. } => in_recovery,
                AgentState::Terminal(_) => false,
            };
            if !applies {
                return false;
            }
            if s.attempts >= STORAGE_ATTEMPTS {
                s.state = AgentState::Terminal(reason.to_string());
                terminal = true;
            } else {
                s.attempts += 1;
                s.state = AgentState::Recovering {
                    attempt: s.attempts,
                };
            }
            true
        });
        if terminal {
            log::error!(target: "pidroid::diag", "storage unrecoverable: {reason}");
            let detail = json!({ "reason": reason, "offer": "export" });
            if let Err(e) = self.policy.add_notice(NoticeKind::StorageTerminal, detail) {
                log::error!(target: "pidroid::diag", "StorageTerminal notice lost: {e}");
            }
        } else {
            log::warn!(target: "pidroid::diag", "storage failed: {reason}");
        }
        self.wake.notify_one();
    }

    /// Whether commits to database `name` are observed.
    pub(crate) fn watches(&self, name: &str) -> bool {
        name == self.watched_db
    }

    /// Test hook: whether this commit should fail (consumes one injected failure). Unless
    /// [`Diag::fail_commits`] was asked to fail recovery boots too, commits of a recovery boot
    /// are never failed, so a boot completes (Durable commits at every open) and the failures
    /// land on the agent's own work.
    #[cfg(feature = "test-hooks")]
    pub(crate) fn take_injected_failure(&self) -> bool {
        if self.state() != AgentState::Running && !self.fail_in_recovery.load(Ordering::Relaxed) {
            return false;
        }
        self.fail_commits
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| match n {
                0 => None,
                u32::MAX => Some(u32::MAX),
                n => Some(n - 1),
            })
            .is_ok()
    }

    /// How many storage faults there have been: a start that fails with more of them failed on storage.
    pub(crate) fn storage_faults(&self) -> u32 {
        self.storage_faults.load(Ordering::Relaxed)
    }

    /// A boot could not open or write its storage.
    pub(crate) fn storage_fault(&self) {
        self.storage_faults.fetch_add(1, Ordering::Relaxed);
    }

    /// The outcome of a commit to the watched database. The first success while `Running`
    /// resets the attempt count.
    pub(crate) fn committed(&self, ok: bool) {
        if !ok {
            self.storage_faults.fetch_add(1, Ordering::Relaxed);
        }
        if ok {
            self.status.send_if_modified(|s| {
                let reset = s.state == AgentState::Running && s.attempts > 0;
                if reset {
                    s.attempts = 0;
                }
                reset
            });
        }
    }

    /// Test hook: the next `n` commits to the watched database fail (`u32::MAX`: all of
    /// them): only those made while `Running`, or also a recovery boot's (`in_recovery`).
    #[cfg(feature = "test-hooks")]
    pub fn fail_commits(&self, n: u32, in_recovery: bool) {
        self.fail_in_recovery.store(in_recovery, Ordering::Relaxed);
        self.fail_commits.store(n, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A diag over a fresh `policy.db` in the returned directory (removed when dropped).
    fn diag() -> (tempfile::TempDir, Arc<Diag>) {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        (dir, Diag::new(policy, "h.db"))
    }

    fn storage_failed(d: &Diag) {
        d.report(&json!({"kind": "storage_failed", "error": "Error: disk"}))
            .unwrap();
    }

    #[test]
    fn failed_boots_count_as_attempts() {
        let (_dir, d) = diag();
        storage_failed(&d);
        assert_eq!(d.state(), AgentState::Recovering { attempt: 1 });
        // A report from the boot under way is not another failure.
        storage_failed(&d);
        assert_eq!(d.state(), AgentState::Recovering { attempt: 1 });
        d.boot_failed("boot 1");
        assert_eq!(d.state(), AgentState::Recovering { attempt: 2 });
        d.boot_failed("boot 2");
        assert_eq!(d.state(), AgentState::Recovering { attempt: 3 });
        d.boot_failed("boot 3");
        assert_eq!(d.state(), AgentState::Terminal("boot 3".into()));
        // Terminal is final: nothing moves it, and there is one notice.
        storage_failed(&d);
        d.booted();
        d.committed(true);
        assert_eq!(d.state(), AgentState::Terminal("boot 3".into()));
        let notices = d.policy.notices().unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, NoticeKind::StorageTerminal);
    }

    #[test]
    fn only_a_commit_while_running_resets() {
        let (_dir, d) = diag();
        storage_failed(&d);
        // A recovery boot's commit does not reset the count.
        d.committed(true);
        assert_eq!(d.attempts(), 1);
        d.booted();
        assert_eq!(d.state(), AgentState::Running);
        d.committed(false);
        assert_eq!(d.attempts(), 1);
        d.committed(true);
        assert_eq!(d.attempts(), 0);
    }

    #[test]
    fn failure_during_resolved_boot_counts() {
        let (_dir, d) = diag();
        storage_failed(&d);
        d.boot_started();
        // Storage fails during the boot, yet the boot call resolves.
        storage_failed(&d);
        assert_eq!(d.state(), AgentState::Recovering { attempt: 1 });
        d.booted();
        assert_eq!(d.state(), AgentState::Recovering { attempt: 2 });
        // The next attempt starts clean and boots.
        d.boot_started();
        d.booted();
        assert_eq!(d.state(), AgentState::Running);
        assert_eq!(d.attempts(), 2);
    }

    #[test]
    fn report_error_is_cut() {
        let (_dir, d) = diag();
        let long = "é".repeat(REPORT_ERROR_MAX);
        d.report(&json!({"kind": "task_error", "error": long}))
            .unwrap();
        let stored = d.reports(1).unwrap();
        let error = stored[0]["error"].as_str().unwrap();
        assert!(error.len() <= REPORT_ERROR_MAX && error.len() > REPORT_ERROR_MAX - 2);
        assert!(error.chars().all(|c| c == 'é'));
    }

    #[test]
    fn whole_report_is_capped() {
        let (_dir, d) = diag();
        let big = "x".repeat(4 * REPORT_MAX);
        let ctl = "\u{1}".repeat(REPORT_ERROR_MAX);
        d.report(&json!({"kind": "k".repeat(500), "error": ctl, "detail": big}))
            .unwrap();
        let stored = &d.reports(1).unwrap()[0];
        assert!(
            stored.to_string().len() <= REPORT_MAX,
            "{}",
            stored.to_string().len()
        );
        assert_eq!(stored["truncated"], true);
        assert_eq!(stored["kind"].as_str().unwrap().len(), REPORT_KIND_MAX);
        // A report under the cap is stored whole.
        d.report(&json!({"kind": "small", "detail": "x"})).unwrap();
        assert_eq!(
            d.reports(1).unwrap()[0],
            json!({"kind": "small", "detail": "x"})
        );
    }

    #[test]
    fn watches_only_its_database() {
        let (_dir, d) = diag();
        assert!(d.watches("h.db"));
        assert!(!d.watches("telemetry.db"));
    }
}
