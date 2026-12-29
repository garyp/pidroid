//! Turning on a version that is not ready to run as it is: one PiDroid set aside, or one made for an earlier PiDroid.
//! Design: `docs/superpowers/specs/2026-12-27-turn-a-set-aside-version-back-on-design.md`.
//!
//! A version that fits the installed base is unmarked, forgotten by the boot watchdog and switched to like any other,
//! so a restart that fails sets it aside again. One made for an earlier base goes through the update's replay and check
//! ([`reconcile`]) while it stays as it is: the running version changes only if the check passes. Only the trusted UI
//! asks for either.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::generations::{GenMeta, GenerationStore};
use super::install::{
    blocking, disk, read_base, switch_runtime, write_failed, InstallEnv, InstallError,
};
use super::overlay::Overlay;
use super::reconcile::{self, Outcome, ReconcileEnv};
use super::source::BaseTree;
use super::watchdog::BootWatchdog;

/// A version whose commits have to be replayed onto the installed base before it can run.
pub(super) struct Earlier {
    id: u64,
    overlay: Overlay,
    meta: GenMeta,
    base: BaseTree,
}

fn made_for_earlier_here(root: &Path, id: u64) -> Result<Option<Earlier>, InstallError> {
    let store = GenerationStore::open(root).map_err(disk)?;
    // A set-aside version is for [`try_again`]; one that cannot be read is left to the switch, which refuses a
    // missing one, and a start, which says what is wrong with a damaged one.
    if store
        .list()
        .iter()
        .any(|g| g.id == id && g.parked.is_some())
    {
        return Ok(None);
    }
    let Ok((overlay, meta)) = store.read_generation(id) else {
        return Ok(None);
    };
    let (base, _) = read_base(root)?;
    Ok(
        (!reconcile::fits(&meta, &overlay, &base.manifest)).then_some(Earlier {
            id,
            overlay,
            meta,
            base,
        }),
    )
}

/// Generation `id` when it is not set aside and was made for an earlier PiDroid.
pub(super) async fn made_for_earlier(
    root: &Path,
    id: u64,
) -> Result<Option<Earlier>, InstallError> {
    let root = root.to_path_buf();
    blocking(move || made_for_earlier_here(&root, id)).await
}

/// The reason generation `id` is set aside with, if it is; an error when it is gone or an update replaced it.
fn set_aside_reason(store: &GenerationStore, id: u64) -> Result<Option<String>, InstallError> {
    let found = store
        .list()
        .into_iter()
        .find(|g| g.id == id)
        .ok_or(InstallError::Gone)?;
    match found.parked {
        Some(why) if reconcile::replaced_by(&why).is_some() => Err(InstallError::Replaced),
        why => Ok(why),
    }
}

/// Unmarks generation `id` and makes it active, for a restart or the next start to boot.
fn unmark_and_activate(root: &Path, store: &GenerationStore, id: u64) -> Result<(), InstallError> {
    // A count left from before would set the version aside at its next start.
    BootWatchdog::new(root).forget(id).map_err(write_failed)?;
    store.unpark_and_activate(id).map_err(write_failed)
}

/// What [`try_again`] found on disk.
enum Found {
    Fits {
        previous: Option<u64>,
        why: Option<String>,
    },
    Earlier(Box<Earlier>),
}

/// Turns generation `id` on, set aside or not. When it does not work, the version that ran before keeps running and
/// this one stays set aside.
pub async fn try_again(env: &InstallEnv, id: u64) -> Result<(), InstallError> {
    let _one = env.lock.lock().await;
    if env.host.closed() {
        return Err(InstallError::Stopped);
    }
    let root = env.root.clone();
    let found = blocking(move || {
        let store = GenerationStore::open(&root).map_err(disk)?;
        let why = set_aside_reason(&store, id)?;
        let (overlay, meta) = store.read_generation(id).map_err(disk)?;
        let (base, _) = read_base(&root)?;
        if !reconcile::fits(&meta, &overlay, &base.manifest) {
            return Ok(Found::Earlier(Box::new(Earlier {
                id,
                overlay,
                meta,
                base,
            })));
        }
        let previous = store.active_generation();
        unmark_and_activate(&root, &store, id)?;
        Ok(Found::Fits { previous, why })
    })
    .await?;
    let (previous, why) = match found {
        Found::Earlier(earlier) => return carry_forward(env, *earlier).await,
        Found::Fits { previous, why } => (previous, why),
    };
    if previous == Some(id) {
        return Ok(());
    }
    let switched = switch_runtime(env, Some(id), previous).await;
    settle(env, id, why, &switched).await;
    switched.map_err(of_a_retry)
}

/// A failed switch in the words for a version tried again, which is not "the new code".
fn of_a_retry(e: InstallError) -> InstallError {
    match e {
        InstallError::StartFailed(why) => InstallError::RetryFailed(why),
        InstallError::StartFailedRetryable(why) => InstallError::RetryFailedForNow(why),
        e => e,
    }
}

/// After the switch to version `id`: a check an update left waiting goes once the user's choice stays, and a version
/// that was set aside and did not start stays set aside, with its earlier reason when the switch gave it no new one.
async fn settle(
    env: &InstallEnv,
    id: u64,
    why: Option<String>,
    switched: &Result<(), InstallError>,
) {
    let root = env.root.clone();
    let stays = matches!(switched, Ok(()) | Err(InstallError::Stopped));
    let settled = blocking(move || {
        if stays {
            reconcile::clear_deferred(&root);
            return Ok(());
        }
        let Some(why) = why else { return Ok(()) };
        let store = GenerationStore::open(&root).map_err(disk)?;
        if store
            .list()
            .iter()
            .any(|g| g.id == id && g.parked.is_none())
        {
            store.park(id, &why).map_err(write_failed)?;
        }
        Ok(())
    })
    .await;
    // The switch's own error is what the user is told.
    if let Err(e) = settled {
        log::warn!(target: "pidroid::jsbuild", "setting generation {id} aside again: {e}");
    }
}

/// Replays `earlier` onto the installed base, checks it, and switches to the version that makes. The caller holds
/// [`InstallEnv::lock`].
pub(super) async fn carry_forward(env: &InstallEnv, earlier: Earlier) -> Result<(), InstallError> {
    let Earlier {
        id,
        overlay,
        meta,
        base,
    } = earlier;
    let (evaluator, disk_space) = env.host.checker();
    let at: PathBuf = env.root.clone();
    let store = blocking(move || GenerationStore::open(&at).map_err(disk)).await?;
    let check = ReconcileEnv {
        root: env.root.clone(),
        store: Arc::new(store),
        evaluator,
        clock: env.clock.clone(),
        disk: disk_space,
    };
    // A check builds and tries the code, which a close does not wait for.
    let rec = tokio::select! {
        rec = reconcile::reconcile(&check, &meta, &overlay, &base) => rec,
        () = env.host.closing() => return Err(InstallError::CheckDeferred),
    };
    if env.host.closed() {
        return Err(InstallError::CheckDeferred);
    }
    // With storage low a failure may be for want of room.
    let low = check.disk.low(&env.root);
    if matches!(rec.outcome, Outcome::Deferred(_))
        || (low && matches!(rec.outcome, Outcome::Failed(_)))
    {
        return Err(InstallError::CheckDeferred);
    }
    let (root, store, now) = (env.root.clone(), check.store.clone(), env.clock.now_ms());
    if let Some(why) = reconcile::failure_reason(&rec.outcome) {
        // The message says it did not work with this PiDroid; it needs the cause alone.
        let shown = match &rec.outcome {
            Outcome::Failed(cause) => cause.clone(),
            _ => why.clone(),
        };
        let shown = format!("{}.", shown.trim_end_matches('.'));
        blocking(move || {
            store.park(id, &why).map_err(write_failed)?;
            reconcile::clear_deferred_of(&root, id);
            Ok(())
        })
        .await?;
        return Err(InstallError::CheckFailed(shown));
    }
    let (previous, installed) = blocking(move || {
        let previous = store.active_generation();
        let report = reconcile::persist(&root, &store, id, &meta, &base, rec, now, low, false)
            .map_err(write_failed)?;
        // The version is replaced now: no check of it is waiting any more.
        reconcile::clear_deferred_of(&root, id);
        Ok((previous, report.generation))
    })
    .await?;
    let Some(new) = installed else {
        // Nothing of PiDroid's code is left to run; the row says what became of the version.
        return Ok(());
    };
    let switched = switch_runtime(env, Some(new), previous).await;
    settle(env, new, None, &switched).await;
    switched.map_err(of_a_retry)
}

/// [`try_again`] with no agent running: only the disk changes. The next start replays a version made for an earlier
/// PiDroid, and sets one that does not work aside again, running the original code.
pub fn try_again_offline(root: &Path, id: u64) -> Result<(), InstallError> {
    let store = GenerationStore::open(root).map_err(disk)?;
    set_aside_reason(&store, id)?;
    unmark_and_activate(root, &store, id)?;
    reconcile::clear_deferred(root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;
    use crate::broker::SystemClock;
    use crate::disk_space::DiskSpace;
    use crate::jsbuild::generations::Change;
    use crate::jsbuild::install::{set_generation, InstallHost, RestartFailure};
    use crate::jsbuild::reconcile::tests::{fixture, Fake, Fixture, A0, A1, A_EDIT};
    use crate::jsbuild::reconcile::Evaluate;
    use crate::jsbuild::watchdog::MAX_FAILED_BOOTS;

    struct Host {
        root: PathBuf,
        evaluator: Arc<Fake>,
        restarts: Mutex<Vec<Option<u64>>>,
        /// One answer per restart, then Ok.
        answers: Mutex<VecDeque<Result<(), RestartFailure>>>,
    }

    #[async_trait]
    impl InstallHost for Host {
        async fn when_idle(&self) -> bool {
            true
        }
        fn closed(&self) -> bool {
            false
        }
        async fn closing(&self) {
            std::future::pending().await
        }
        async fn restart_onto_active(&self) -> Result<(), RestartFailure> {
            let active = GenerationStore::peek(&self.root).and_then(|s| s.active_generation());
            self.restarts.lock().unwrap().push(active);
            self.answers.lock().unwrap().pop_front().unwrap_or(Ok(()))
        }
        fn checker(&self) -> (Arc<dyn Evaluate>, DiskSpace) {
            (self.evaluator.clone(), DiskSpace::default())
        }
    }

    /// An edit of `src/a.ts` made on an earlier PiDroid, the newer base installed beside it.
    fn earlier() -> Fixture {
        fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0), ("src/b.ts", A1)],
            crate::agent::INTERFACE_VERSION,
        )
    }

    /// The same edit made on the installed base: nothing to replay.
    fn current() -> Fixture {
        fixture(
            &[("src/a.ts", A0)],
            &[("edit a", &[("src/a.ts", Some(A_EDIT))])],
            &[("src/a.ts", A0)],
            crate::agent::INTERFACE_VERSION,
        )
    }

    /// Makes `f`'s generation one that fits its base.
    fn fit(f: &Fixture) {
        let store = GenerationStore::open(f.dir.path()).unwrap();
        let (overlay, mut meta) = store.read_generation(f.old_id).unwrap();
        meta.base_commit = f.new_base.manifest.repo_commit.clone();
        let path = f
            .dir
            .path()
            .join(format!("js/overlay/{}/meta.json", f.old_id));
        std::fs::write(path, serde_json::to_vec(&meta).unwrap()).unwrap();
        overlay.validate(&f.new_base.manifest).unwrap();
    }

    fn env(f: &Fixture, evaluator: Arc<Fake>) -> (InstallEnv, Arc<Host>) {
        let host = Arc::new(Host {
            root: f.dir.path().to_path_buf(),
            evaluator,
            restarts: Mutex::default(),
            answers: Mutex::default(),
        });
        let env = InstallEnv {
            root: f.dir.path().to_path_buf(),
            proposals: Arc::default(),
            host: host.clone(),
            clock: Arc::new(SystemClock),
            lock: Arc::default(),
        };
        (env, host)
    }

    fn set_aside(f: &Fixture, why: &str) {
        let store = GenerationStore::open(f.dir.path()).unwrap();
        store.park(f.old_id, why).unwrap();
        store.activate(None).unwrap();
    }

    fn parked(f: &Fixture, id: u64) -> Option<String> {
        let store = GenerationStore::open(f.dir.path()).unwrap();
        store
            .list()
            .into_iter()
            .find(|g| g.id == id)
            .unwrap()
            .parked
    }

    fn active(f: &Fixture) -> Option<u64> {
        GenerationStore::open(f.dir.path())
            .unwrap()
            .active_generation()
    }

    fn failure(retryable: bool) -> RestartFailure {
        RestartFailure {
            reason: "boom".into(),
            retryable,
        }
    }

    #[tokio::test]
    async fn a_version_the_watchdog_set_aside_runs_again_with_a_fresh_count() {
        let f = current();
        fit(&f);
        let watchdog = BootWatchdog::new(f.dir.path());
        for _ in 0..MAX_FAILED_BOOTS {
            watchdog.record_start(f.old_id).unwrap();
        }
        set_aside(&f, "it kept PiDroid from starting");
        let (env, host) = env(&f, Fake::passing());
        try_again(&env, f.old_id).await.unwrap();
        assert_eq!(active(&f), Some(f.old_id));
        assert_eq!(parked(&f, f.old_id), None);
        assert_eq!(watchdog.should_boot_base(), None);
        assert_eq!(*host.restarts.lock().unwrap(), vec![Some(f.old_id)]);
    }

    #[tokio::test]
    async fn a_retry_that_does_not_start_is_set_aside_again_and_goes_back() {
        for (retryable, why) in [(false, "it did not start: boom"), (true, "old reason")] {
            let f = current();
            fit(&f);
            set_aside(&f, "old reason");
            let (env, host) = env(&f, Fake::passing());
            host.answers
                .lock()
                .unwrap()
                .push_back(Err(failure(retryable)));
            assert!(try_again(&env, f.old_id).await.is_err());
            assert_eq!(active(&f), None, "retryable: {retryable}");
            assert_eq!(parked(&f, f.old_id).as_deref(), Some(why));
        }
    }

    /// A version whose check was waiting stops waiting once it is carried forward, even if the new one does not start.
    #[tokio::test]
    async fn a_carried_forward_version_waits_for_no_check() {
        let f = earlier();
        set_aside(&f, "old reason");
        let record = f.dir.path().join("js/overlay/reconcile-deferred.json");
        let waiting = format!(
            r#"{{"id":{},"base":"x","attempts":1,"counted_ms":1}}"#,
            f.old_id
        );
        std::fs::write(&record, waiting).unwrap();
        let (env, host) = env(&f, Fake::passing());
        host.answers.lock().unwrap().push_back(Err(failure(false)));
        assert!(try_again(&env, f.old_id).await.is_err());
        assert!(!record.exists());
    }

    /// The restart back to what ran fails too: the version is still set aside, with its reason.
    #[tokio::test]
    async fn a_retry_that_cannot_go_back_either_keeps_the_version_set_aside() {
        let f = current();
        fit(&f);
        set_aside(&f, "old reason");
        let (env, host) = env(&f, Fake::passing());
        host.answers
            .lock()
            .unwrap()
            .extend([Err(failure(true)), Err(failure(true))]);
        assert!(matches!(
            try_again(&env, f.old_id).await,
            Err(InstallError::StuckAfterFailedStart(..))
        ));
        assert_eq!(parked(&f, f.old_id).as_deref(), Some("old reason"));
        assert_eq!(active(&f), None);
    }

    /// A retry that does not stick leaves another version's waiting check in place.
    #[tokio::test]
    async fn a_retry_that_does_not_start_keeps_a_waiting_check() {
        let f = current();
        fit(&f);
        set_aside(&f, "old reason");
        let record = f.dir.path().join("js/overlay/reconcile-deferred.json");
        std::fs::write(
            &record,
            r#"{"id":99,"base":"x","attempts":1,"counted_ms":1}"#,
        )
        .unwrap();
        let (env, host) = env(&f, Fake::passing());
        host.answers.lock().unwrap().push_back(Err(failure(false)));
        assert!(try_again(&env, f.old_id).await.is_err());
        assert!(record.exists());
        set_aside(&f, "old reason");
        try_again(&env, f.old_id).await.unwrap();
        assert!(!record.exists());
    }

    #[tokio::test]
    async fn a_replaced_or_unknown_version_is_refused() {
        let f = current();
        fit(&f);
        set_aside(&f, "all of its changes are now part of PiDroid");
        let (env, host) = env(&f, Fake::passing());
        assert_eq!(try_again(&env, f.old_id).await, Err(InstallError::Replaced));
        assert_eq!(try_again(&env, 99).await, Err(InstallError::Gone));
        assert_eq!(
            try_again_offline(f.dir.path(), f.old_id),
            Err(InstallError::Replaced)
        );
        assert!(parked(&f, f.old_id).is_some());
        assert!(host.restarts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_version_for_an_earlier_pidroid_that_passes_the_check_is_carried_forward() {
        let f = earlier();
        set_aside(&f, "PiDroid could not check it against the updated version");
        let (env, host) = env(&f, Fake::passing());
        try_again(&env, f.old_id).await.unwrap();
        let new = active(&f).unwrap();
        assert_ne!(new, f.old_id);
        assert_eq!(*host.restarts.lock().unwrap(), vec![Some(new)]);
        assert_eq!(
            reconcile::replaced_by(&parked(&f, f.old_id).unwrap()),
            Some(reconcile::Replaced::CarriedInto(new))
        );
        assert!(!f
            .dir
            .path()
            .join("js/overlay/reconcile-notice.json")
            .exists());
    }

    /// The version "Try again" carries forward keeps what was approved, and the changes an update dropped.
    #[tokio::test]
    async fn a_carried_forward_version_keeps_its_record() {
        let f = earlier();
        let change = |commit: Option<&str>, approved: &str| Change {
            commit: commit.map(Into::into),
            approved: approved.into(),
        };
        let (dropped, approved) = ("d".repeat(40), "a".repeat(40));
        let store = GenerationStore::open(f.dir.path()).unwrap();
        let (_, mut meta) = store.read_generation(f.old_id).unwrap();
        meta.changes = vec![
            change(None, &dropped),
            change(Some(&f.commits[0]), &approved),
        ];
        let path = format!("js/overlay/{}/meta.json", f.old_id);
        std::fs::write(f.dir.path().join(path), serde_json::to_vec(&meta).unwrap()).unwrap();
        set_aside(&f, "old reason");
        let (env, _) = env(&f, Fake::passing());
        try_again(&env, f.old_id).await.unwrap();
        let (_, _, carried) = GenerationStore::open(f.dir.path())
            .unwrap()
            .active()
            .unwrap();
        assert_ne!(carried.commit, f.commits[0]);
        assert_eq!(
            carried.changes,
            [
                change(None, &dropped),
                change(Some(&carried.commit), &approved)
            ]
        );
    }

    #[tokio::test]
    async fn a_failed_check_keeps_what_runs_and_gives_the_new_reason() {
        let f = earlier();
        set_aside(&f, "old reason");
        let (env, host) = env(&f, Fake::failing_when(|_| true));
        let err = try_again(&env, f.old_id).await.unwrap_err();
        assert!(matches!(err, InstallError::CheckFailed(_)), "{err}");
        assert_eq!(active(&f), None);
        assert!(parked(&f, f.old_id)
            .unwrap()
            .starts_with("it did not work with the updated PiDroid"));
        assert!(host.restarts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_check_that_cannot_run_changes_nothing() {
        let f = earlier();
        set_aside(&f, "old reason");
        let (env, _) = env(&f, Fake::passing().transient(true));
        assert_eq!(
            try_again(&env, f.old_id).await,
            Err(InstallError::CheckDeferred)
        );
        assert_eq!(parked(&f, f.old_id).as_deref(), Some("old reason"));
        assert_eq!(active(&f), None);
    }

    #[tokio::test]
    async fn turning_on_an_earlier_version_that_is_not_set_aside_replays_it_too() {
        let f = earlier();
        GenerationStore::open(f.dir.path())
            .unwrap()
            .activate(None)
            .unwrap();
        let ev = Fake::passing();
        let (env, _) = env(&f, ev.clone());
        set_generation(&env, Some(f.old_id)).await.unwrap();
        assert_eq!(ev.calls(), 1);
        assert_ne!(active(&f), Some(f.old_id));
    }

    #[test]
    fn with_no_agent_a_retry_is_left_for_the_next_start() {
        let f = earlier();
        set_aside(&f, "old reason");
        try_again_offline(f.dir.path(), f.old_id).unwrap();
        assert_eq!(active(&f), Some(f.old_id));
        assert_eq!(parked(&f, f.old_id), None);
    }
}
