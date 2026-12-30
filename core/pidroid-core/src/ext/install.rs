//! Allowing an extension with packages: everything that happens before anything is installed ([`prepare_install`]),
//! and the installs under way, which the user can stop and `App` ends when it closes its agent ([`Installs`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use tokio::sync::{watch, Notify};

use super::bundle::{locked, BuildDeps, BuildFail, Staged};
use super::{proposal, ExtError, ExtTests, ExtensionStore, TestError};
use crate::jsbuild::packages::{add, CheckedEntry, FetchEnv, Progress, Reason};
use crate::review::{Failure, Review};

/// Tells one install to stop.
#[derive(Clone, Default)]
pub(crate) struct Stopper(Arc<(AtomicBool, Notify)>);

impl Stopper {
    fn stop(&self) {
        self.0 .0.store(true, Ordering::SeqCst);
        self.0 .1.notify_waiters();
    }

    /// For blocking work, which looks at it between steps.
    fn flag(&self) -> &AtomicBool {
        &self.0 .0
    }

    fn is_stopped(&self) -> bool {
        self.flag().load(Ordering::SeqCst)
    }

    async fn stopped(&self) {
        let told = self.0 .1.notified();
        tokio::pin!(told);
        // Listening before the look, so a stop in between is not missed.
        told.as_mut().enable();
        if !self.is_stopped() {
            told.await;
        }
    }
}

struct Running {
    /// What it is doing, as the card says it.
    progress: String,
    stop: Stopper,
    /// Nothing is placed yet, so it can still be stopped.
    stoppable: bool,
}

/// The downloads and installs under way: an install under its review's id.
#[derive(Default)]
pub(crate) struct Installs(watch::Sender<BTreeMap<String, Running>>);

/// One install's entry in [`Installs`], removed when dropped.
pub(crate) struct Run {
    installs: watch::Sender<BTreeMap<String, Running>>,
    id: String,
    pub stop: Stopper,
}

impl Run {
    pub fn progress(&self, text: &str) {
        self.installs.send_modify(|all| {
            if let Some(running) = all.get_mut(&self.id) {
                running.progress = text.to_owned();
            }
        });
    }

    /// From here it can no longer be stopped. `false`: it was stopped already.
    pub fn commit(&self) -> bool {
        let mut go = false;
        self.installs.send_modify(|all| {
            if let Some(running) = all.get_mut(&self.id) {
                // Under the same lock as [`Installs::stop`], so a stop is either seen here or refused there.
                go = !running.stop.is_stopped();
                running.stoppable = false;
                running.progress = "Installing".into();
            }
        });
        go
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.installs.send_modify(|all| {
            all.remove(&self.id);
        });
    }
}

impl Installs {
    pub fn start(&self, id: &str) -> Run {
        let stop = Stopper::default();
        self.0.send_modify(|all| {
            let running = Running {
                progress: "Preparing".into(),
                stop: stop.clone(),
                stoppable: true,
            };
            all.insert(id.to_owned(), running);
        });
        Run {
            installs: self.0.clone(),
            id: id.to_owned(),
            stop,
        }
    }

    /// [`Installs::start`] of the download a turn-on waits for, which has no review.
    pub fn start_turn_on(&self) -> Run {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        self.start(&format!("turn-on {}", NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    pub fn contains(&self, id: &str) -> bool {
        self.0.borrow().contains_key(id)
    }

    /// What the install of review `id` is doing and whether it can still be stopped.
    pub fn state(&self, id: &str) -> Option<(String, bool)> {
        self.0
            .borrow()
            .get(id)
            .map(|r| (r.progress.clone(), r.stoppable && !r.stop.is_stopped()))
    }

    /// Stops the install of review `id`, unless nothing can be stopped any more.
    pub fn stop(&self, id: &str) {
        self.0.send_modify(|all| {
            if let Some(running) = all.get(id).filter(|r| r.stoppable) {
                running.stop.stop();
            }
        });
    }

    /// Stops every install and waits until each has ended.
    pub async fn stop_all(&self) {
        let mut all = self.0.subscribe();
        self.0.send_modify(|all| {
            for running in all.values() {
                running.stop.stop();
            }
        });
        // The sender is `self`, so this cannot fail.
        let _ = all.wait_for(BTreeMap::is_empty).await;
    }
}

/// What an install is made with, taken from the agent so that none of it holds the agent's slot.
pub(crate) struct InstallDeps {
    pub env: FetchEnv,
    pub build: BuildDeps,
    pub store: Arc<ExtensionStore>,
    pub tests: Arc<ExtTests>,
}

/// Stores `entries`, the packages an installed version lacks, unless `stop` is told to first. The error is for the
/// user.
pub(crate) async fn download(
    deps: &InstallDeps,
    entries: &[CheckedEntry],
    stop: &Stopper,
) -> Result<(), String> {
    let packages = deps.build.package_store().map_err(|e| e.to_string())?;
    let downloading = add(packages, &deps.env, entries, &|_| {});
    tokio::select! {
        biased;
        () = stop.stopped() => Err(stopped().reason),
        added = downloading => added.map_err(|e| e.to_string()),
    }
}

pub(crate) fn stopped() -> Failure {
    Failure {
        reason: "Stopped.".into(),
        retry: true,
    }
}

fn failed(reason: impl Into<String>, retry: bool) -> Failure {
    Failure {
        reason: reason.into(),
        retry,
    }
}

/// Downloads the packages of `review`'s staged files, builds them and runs their tests. What it returns is the build
/// to install; on a failure or a stop nothing of it is left, but the packages stored.
pub(crate) async fn prepare_install(
    deps: &InstallDeps,
    review: &Review,
    progress: &(dyn Fn(String) + Send + Sync),
    stop: &Stopper,
) -> Result<Staged, Failure> {
    let store = deps.store.clone();
    let id = review.id.clone();
    let (snap, m, lock) = tokio::task::spawn_blocking(move || {
        let snap = store.staged(&id).map_err(|e| {
            let retry = matches!(e, ExtError::Io(_) | ExtError::Policy(_));
            failed(e.to_string(), retry)
        })?;
        let m = snap.manifest().map_err(|e| failed(e, false))?;
        let (_, lock) = locked(&snap.files)
            .map_err(|e| failed(e, false))?
            .ok_or_else(|| failed("it needs no packages", false))?;
        Ok::<_, Failure>((snap, m, lock))
    })
    .await
    .map_err(|e| failed(format!("Installing stopped: {e}"), true))??;

    let entries = lock.entries();
    let packages = deps
        .build
        .package_store()
        .map_err(|e| failed(e.to_string(), true))?;
    let note = |p: Progress| {
        progress(format!(
            "Downloading {} of {}: {}",
            p.done + 1,
            p.total,
            p.package
        ))
    };
    let downloading = add(packages, &deps.env, &entries, &note);
    tokio::select! {
        biased;
        () = stop.stopped() => return Err(stopped()),
        added = downloading => added.map_err(|e| {
            let retry = !matches!(e.reason, Reason::Refused(_));
            failed(e.to_string(), retry)
        })?,
    }

    progress("Building".into());
    let (builds, build_deps, stopping) = (deps.store.builds(), deps.build.clone(), stop.clone());
    // Waited for even after a stop, which ends it: its folder is gone when this returns.
    let built = tokio::task::spawn_blocking(move || {
        let staged = builds.make(&build_deps, &snap, &m, stopping.flag())?;
        let prepared = builds.load_staged(&staged, &snap, &m)?;
        Ok::<_, BuildFail>((staged, prepared))
    })
    .await
    .map_err(|e| failed(format!("Building it panicked: {e}"), true))?;
    if stop.is_stopped() {
        return Err(stopped());
    }
    let (staged, prepared) = built.map_err(|e| match e {
        BuildFail::Version(why) => failed(why, false),
        BuildFail::Later(why) => failed(why, true),
        e @ BuildFail::Memory { .. } => failed(
            format!(
                "This can't be installed right now. {e} Close other apps and ask the assistant to propose it again, \
                 or ask it to use smaller packages."
            ),
            true,
        ),
    })?;

    progress("Testing".into());
    let report = tokio::select! {
        biased;
        () = stop.stopped() => return Err(stopped()),
        report = deps.tests.run_built(prepared) => report,
    };
    match report {
        Ok(report) if report.ok() => Ok(staged),
        Ok(report) => Err(failed(
            format!(
                "Its tests fail ({} of {}):{}",
                report.failed_count,
                report.passed_count + report.failed_count,
                proposal::failure_list(&report)
            ),
            false,
        )),
        Err(TestError::Failed(why)) => {
            Err(failed(format!("Its tests could not run: {why}"), false))
        }
        Err(TestError::Unavailable(why) | TestError::ConverterFailed(why)) => {
            Err(failed(why, true))
        }
    }
}
