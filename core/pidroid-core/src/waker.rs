//! The wake plan: what keeps the process awake for the agent (spec §7.1). Rust decides it from
//! the agent's [`WakeState`]; the platform (Kotlin on Android) only carries it out through
//! [`Platform::apply`].

#[cfg(feature = "test-hooks")]
use std::sync::{Arc, Mutex};

use crate::agent::WakeState;
use crate::broker::PendingApproval;
use crate::ui::api::types::UiQuestion;

/// A sleep due this soon (ms) keeps the service running instead of parking on an alarm.
pub const GRACE_MS: u64 = 120_000;
/// While work runs, the alarm is re-armed this far ahead (ms): it fires only if the process died.
/// The release value; the debug APK sets a shorter one through
/// [`crate::app::AppConfig::heartbeat_ms`] (its jni init).
pub const HEARTBEAT_MS: u64 = 60_000;
/// The longest each wakelock acquire holds (ms); every applied plan renews it.
pub const WAKELOCK_CAP_MS: u64 = 600_000;
/// Background work stays awake at most this long (ms) with no UI attached; then it pauses until
/// the user opens the app or taps **Keep going** (`App::keep_going`).
pub const AWAKE_CAP_MS: u64 = 3_600_000;
/// After this many resume failures in a row (other than a runtime restart), the plan stops
/// holding the wakelock and only arms the alarm [`FAILED_RESUME_RETRY_MS`] ahead.
pub const MAX_FAILED_RESUMES: u32 = 3;
/// How far ahead (ms) the alarm retries a resume that keeps failing.
pub const FAILED_RESUME_RETRY_MS: u64 = 3_600_000;

/// What the platform keeps armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WakePlan {
    /// Run the foreground service.
    pub service: bool,
    /// Hold the wakelock, for at most this long (renewed by the next plan).
    pub wakelock_ms: Option<u64>,
    /// The one exact alarm, epoch ms; `None` cancels it.
    pub alarm_at_ms: Option<u64>,
}

impl WakePlan {
    /// Nothing armed.
    pub const OFF: WakePlan = WakePlan {
        service: false,
        wakelock_ms: None,
        alarm_at_ms: None,
    };

    /// The service and wakelock on, the alarm at `at`.
    const fn awake(at: u64) -> Self {
        Self {
            service: true,
            wakelock_ms: Some(WAKELOCK_CAP_MS),
            alarm_at_ms: Some(at),
        }
    }
}

/// The plan under the awake cap's pause: no service and no wakelock, and only the must-fire
/// alarm (`WakeState::alarm_at_ms`) armed, so a due schedule still wakes the phone and
/// clears the pause ([`crate::app::App::alarm`]).
pub const fn capped(alarm_at_ms: Option<u64>) -> WakePlan {
    WakePlan {
        service: false,
        wakelock_ms: None,
        alarm_at_ms,
    }
}

/// The plan for `wake` at `now_ms`. A sleep due at or before `now + GRACE_MS` (one already
/// past included) keeps the process awake; a later one only arms the alarm.
pub fn plan(wake: WakeState, now_ms: u64, paused: bool) -> WakePlan {
    plan_with(wake, now_ms, paused, HEARTBEAT_MS)
}

/// [`plan`] with the heartbeat `heartbeat_ms` instead of [`HEARTBEAT_MS`].
pub fn plan_with(wake: WakeState, now_ms: u64, paused: bool, heartbeat_ms: u64) -> WakePlan {
    if paused {
        return WakePlan::OFF;
    }
    if wake.active {
        return WakePlan::awake(now_ms.saturating_add(heartbeat_ms));
    }
    match wake.at_ms {
        None => WakePlan::OFF,
        Some(at) if at <= now_ms.saturating_add(GRACE_MS) => WakePlan::awake(at),
        Some(at) => WakePlan {
            service: false,
            wakelock_ms: None,
            alarm_at_ms: Some(at),
        },
    }
}

/// Carries out plans: the foreground service, the wakelock and the alarm.
pub trait Platform: Send + Sync {
    /// Carries out `plan`. Called on every change and every tick, often with an unchanged
    /// plan: it must re-arm the alarm on every call all the same (the platform may have
    /// dropped it), and an `alarm_at_ms` already past fires at once.
    fn apply(&self, plan: &WakePlan);

    /// Arms the alarm at `at_ms` unless one already armed is due sooner (and not yet past),
    /// touching nothing else. While a boot is unsettled (see `crate::app`) it keeps one alarm
    /// armed without stopping a service the alarm started, so a crash before the boot settles
    /// is still recovered.
    fn backstop(&self, at_ms: u64);

    /// The pending approvals changed to `pending` (oldest first): Android shows one
    /// notification per approval while the app is in the background and cancels the rest.
    /// Called with each new list, never twice in a row with the same ids. An empty list means
    /// "cancel every approval notification" (also sent once the agent stops running).
    ///
    /// It is called with `App`'s Inbox lock held, from inside `App`'s status changes: an
    /// implementation must return promptly and must not call back into `App` synchronously
    /// (it would deadlock); hand the list to another thread or queue instead.
    fn approvals(&self, pending: &[PendingApproval]) {
        let _ = pending;
    }

    /// The dialogs waiting for the user changed to `questions`: Android shows one
    /// notification per question while the app is in the background and cancels the rest.
    /// Called as [`Platform::approvals`] is, on the same terms.
    fn questions(&self, questions: &[UiQuestion]) {
        let _ = questions;
    }

    /// The awake cap paused background work (`true`) or that pause cleared (`false`): Android
    /// posts or removes the "paused" notification with its **Keep going** action. Called once
    /// per change, from inside `App`'s plan application: return promptly, never call back into
    /// `App` synchronously.
    fn awake_paused(&self, paused: bool) {
        let _ = paused;
    }
}

/// Test-only: a [`Platform`] that records every plan applied.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub struct RecordingPlatform {
    pub plans: Mutex<Vec<WakePlan>>,
    /// Every [`Platform::backstop`] time.
    pub backstops: Mutex<Vec<u64>>,
    /// The approval ids of every [`Platform::approvals`] call.
    pub approvals: Mutex<Vec<Vec<String>>>,
    /// Every [`Platform::awake_paused`] call.
    pub awake_paused: Mutex<Vec<bool>>,
    /// The run ids of every [`Platform::questions`] call.
    pub questions: Mutex<Vec<Vec<String>>>,
}

#[cfg(feature = "test-hooks")]
impl RecordingPlatform {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

#[cfg(feature = "test-hooks")]
impl Platform for RecordingPlatform {
    fn apply(&self, plan: &WakePlan) {
        self.plans.lock().unwrap().push(*plan);
    }

    fn backstop(&self, at_ms: u64) {
        self.backstops.lock().unwrap().push(at_ms);
    }

    fn approvals(&self, pending: &[PendingApproval]) {
        let ids = pending.iter().map(|p| p.id.0.clone()).collect();
        self.approvals.lock().unwrap().push(ids);
    }

    fn questions(&self, questions: &[UiQuestion]) {
        let ids = questions.iter().map(|q| q.input.run_id.clone()).collect();
        self.questions.lock().unwrap().push(ids);
    }

    fn awake_paused(&self, paused: bool) {
        self.awake_paused.lock().unwrap().push(paused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTIVE: WakeState = WakeState {
        active: true,
        at_ms: None,
        ..WakeState::IDLE
    };

    /// The cap's plan runs nothing and keeps only the must-fire alarm.
    #[test]
    fn capped_plan_keeps_only_the_alarm() {
        assert_eq!(capped(None), WakePlan::OFF);
        let plan = capped(Some(5_000));
        assert!(!plan.service);
        assert_eq!(plan.wakelock_ms, None);
        assert_eq!(plan.alarm_at_ms, Some(5_000));
    }

    /// The release heartbeat stays 60 s: only the debug APK sets a shorter one
    /// ([`crate::app::AppConfig::heartbeat_ms`], in its jni init).
    #[test]
    fn release_heartbeat_is_60_s() {
        assert_eq!(HEARTBEAT_MS, 60_000);
        assert_eq!(
            plan(ACTIVE, 1_000, false),
            plan_with(ACTIVE, 1_000, false, HEARTBEAT_MS)
        );
    }

    /// [`plan_with`] arms the active plan's alarm the given heartbeat ahead, and leaves every
    /// other rule as [`plan`] has it.
    #[test]
    fn plan_with_uses_the_given_heartbeat() {
        let now = 1_000_000;
        assert_eq!(
            plan_with(ACTIVE, now, false, 10_000).alarm_at_ms,
            Some(now + 10_000)
        );
        assert_eq!(
            plan_with(ACTIVE, now, false, 10_000).wakelock_ms,
            Some(WAKELOCK_CAP_MS)
        );
        assert_eq!(plan_with(ACTIVE, now, true, 10_000), WakePlan::OFF);
        let later = WakeState {
            active: false,
            at_ms: Some(now + GRACE_MS + 1),
            ..WakeState::IDLE
        };
        assert_eq!(
            plan_with(later, now, false, 10_000),
            plan(later, now, false)
        );
    }
}
