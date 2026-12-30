//! The per-process core (spec §7.1): starts the [`Agent`] lazily, resumes it single-flight and
//! applies the [`WakePlan`] through a [`Platform`]. Platform code (Kotlin) only calls in here
//! and carries plans out.
//!
//! The agent lives in one slot; every method that uses it holds a read guard for its own call
//! only, and no handle on it ([`crate::broker::ApprovalChannel`], [`crate::broker::GrantAdmin`],
//! [`crate::gateway::ModelBudget`]) leaves a method, so every handle ends with the agent.
//! [`App::shutdown`] takes the agent out of the slot, so it waits for calls in flight (a
//! running `submit` or resume) to return first, for at most [`AgentConfig::close_timeout`].
//! Past that it gives up without closing the agent (the restore path kills the process).
//!
//! A resume that finds storage unrecoverable ([`AgentError::Terminal`]) makes the status
//! `Failed`; the next boot ([`App::app_opened`]) closes that agent and starts a fresh one.
//!
//! The waker task (spawned by the first [`App::start`]) applies a fresh plan on every change
//! of the agent's [`Agent::wake_state`] and every [`AppConfig::tick`] while the plan runs the
//! service. Every status change applies one too; without a running agent, or while paused, it
//! is [`WakePlan::OFF`].
//!
//! Until a boot has settled, nothing that would turn things off is applied: the platform keeps
//! what it has (the stored alarm, a service the alarm started). That covers the time before
//! [`App::start`] decides, the `Starting` status, and a `Running` agent whose first resume has
//! not finished yet (its wake state is still the initial [`WakeState::IDLE`]). Otherwise every
//! process start (a kill recovered by the alarm, a boot) would cancel the backstop alarm and
//! stop the service before the agent had looked at its work. A plan that runs the service (the
//! resumed work reported itself active) is applied at once; a status other than `Starting` or
//! `Running` settles the boot (`Failed` disarms).
//! Meanwhile each such pass arms a backstop alarm [`AppConfig::heartbeat_ms`] ahead
//! ([`Platform::backstop`]), so a crash before the boot settles (in [`Agent::start`], say) is
//! still recovered (spec §7.1: always one exact alarm).
//! A resume task that panics still settles the boot and ends its flight. On Android the alarm
//! receiver also holds the wakelock (capped at [`HEARTBEAT_MS`]) before it starts the service,
//! so an alarm-started boot is not put to sleep while unsettled; the first plan applied renews
//! or releases it (`Waker.holdForAlarm`).
//!
//! A start that fails for a transient reason (a boot timeout under load, the data dir `Locked`
//! while the `:restore` process holds it) is `Failed` like any other: the plan turns
//! [`WakePlan::OFF`], and [`App::alarm`] does not boot again from `Failed` ([`App::wake`]), so
//! the work waits until the user opens the app ([`App::app_opened`] retries). Accepted: it is
//! rare, and after a restore the main app is relaunched anyway.
//!
//! **Awake cap** (plan 2a Task 3). The wake state is a hint from the runtime, so Rust bounds how
//! long it keeps the process awake. While the wake is active and no UI is attached
//! ([`App::set_ui_visible`]: the app process is in the foreground), a window runs; after
//! [`AWAKE_CAP_MS`] of it the work is paused as after a user Stop (the plan is
//! [`WakePlan::OFF`] and nothing resumes, but for the must-fire alarm below), with an
//! `AwakePaused` notice and [`Platform::awake_paused`] (Android's notification with **Keep going**). The window runs
//! while the plan before the cap would hold the wakelock (active work, or a sleep due within
//! the grace window, so a short poll loop counts as awake throughout), on the clock's
//! monotonic time ([`crate::broker::Clock::monotonic_ms`]: a wall-clock change does not move
//! it).
//!
//! The pause also parks in-process work ([`Agent::set_scheduling_paused`]): the runtime arms
//! no wake timer and refuses to enable scheduling, so sleeping tasks (retry backoffs, short
//! polls) send nothing until the pause clears; Durable then resumes them. A task already
//! running is not aborted: pi-durable (1.6.1 through 1.8.0) cannot pause scheduling once
//! enabled, so it goes on until it sleeps, parks or ends, and with the plan OFF the OS may
//! freeze the process first. An approval answered while paused (a user action, from its
//! notification) lets its task run on the same way. `apply_lock` is held across the
//! runtime call that pauses or unpauses; that call is bounded (a quick JS call, or a runtime
//! restart that fails it), so it delays plans only briefly. A boot pushes the current flag
//! once booted and [`App::app_opened`] always unpauses the runtime, so a clearing call lost
//! to a racing restart cannot leave the runtime paused. Opening the app ([`App::app_opened`]) or [`App::keep_going`]
//! clears the pause, and the next window starts then. The one exception to the OFF plan is the
//! must-fire alarm: the runtime reports the earliest sleep of a schedule task as
//! [`WakeState::alarm_at_ms`], the paused plan keeps just that alarm ([`capped`], no service,
//! no wakelock), and when it fires [`App::alarm`] clears the pause as Keep going does. A user
//! Stop cancels it too. The pause is in memory only (preflight
//! P16): after a process death the window starts over, and a boot dismisses any `AwakePaused`
//! notice left. That is accepted: it is a battery guard, not a boundary, and the OFF plan
//! cancels the alarm, so nothing restarts the process by itself.
//!
//! **Installs** (`crate::ext::install`) run beside the agent, holding the app awake. Closing the
//! agent ([`App::shutdown`], a failed agent's close) takes it out of the slot first, then ends them.
//!
//! **Core work** (`crate::awake`). While core work the user started holds the app awake, the plan
//! is computed as if the wake were active, so the service and the wakelock are on, the agent is not
//! closed for waiting on the user, and the awake cap's window runs as for any work. A user Stop
//! still wins.
//!
//! **Waiting on the user** (plan 2c Task 7, owner answer 2: "No, fully pause"). While every
//! live task waits only on the user (an approval card, a call parked at its gate, a script
//! awaiting such calls), the runtime reports its wake inactive with
//! [`WakeState::waiting_on_user`], and the awake cap's window does not run. With no UI attached,
//! `App` closes the agent at once, the clean way ([`Agent::close`]: codemode's sandbox, then the
//! harness, then the runtime), and only then applies the plan that stops the service and releases
//! the wakelock: with neither, Android's cached-apps freezer stops the process about 10 s later,
//! and it must not land mid-close (plan 2c Task 11 fix round 1, owner ruling; there is no waiting
//! window). Every plan pass while the close is under way (an alarm, a kick, the fresh report's
//! wake change) keeps the last plan, and the pass after the close returns applies the new one
//! (fix round 2). With a UI attached the plan applies at once and the close waits for the UI to go.
//! Durable counts no restart for that close (pi-durable 1.8.0
//! `dist/harness/scheduler.js` L389): the waiting tasks become `pending` again, so Android may
//! then stop the process as often as it likes without ending them `restart_limit`
//! (`scheduler.js` L262–264 counts each kill of a `running` task). Approvals stay pending (the
//! broker is closing, so an aborted host call keeps its card) and a call's rerun finds its answer.
//! - **Status.** The status stays `Running`, with the slot empty, so the Inbox and the approval
//!   notifications stay as they are; the plan keeps the alarm of a sleep the report named.
//! - **Reopening.** The next [`App::wake`] reopens it before it resumes: an alarm, an answer
//!   ([`App::answer_ask`], from the notification or the Inbox), [`App::app_opened`] or the
//!   UI attaching ([`App::set_ui_visible`]). Durable then reruns the replay-safe calls. Every
//!   other App or UI call that needs the agent (new input from a surface, opening a
//!   conversation, Settings, a notice's action) reopens it too and waits for a reopen under way
//!   ([`App::slot`]), so none fails with [`AppError::NotRunning`] while the status is `Running`
//!   (final review I1).
//! - **No suspend** while a replay-unsafe call runs ([`WakeState::suspendable`]): a close would
//!   end it `interrupted` (owner answer 6). It still counts as idle.
//! - **Just answered.** The decision is checked again with the agent's lock held (no call in
//!   flight, the approvals unchanged), against a report the runtime evaluates then
//!   ([`Agent::wake_report`], queued after the re-check an answer's delivery starts), so a turn
//!   the user has just answered is never suspended on a waiting set the runtime has not updated
//!   yet (Task 6 M1). While a call is in flight it tries again shortly, keeping the plan.
//!
//! **Failed resumes.** After [`MAX_FAILED_RESUMES`] resumes in a row fail while the last wake
//! kept the process awake (other than with [`AgentError::RuntimeRestarted`], which is retried
//! in place), the plan treats the wake as idle with a sleep [`FAILED_RESUME_RETRY_MS`] after the
//! last failure: no service or wakelock, one alarm that tries again. A successful resume or
//! an app open resets the count. The retry time is wall-clock: it is the alarm's epoch time.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::sync::{watch, RwLock};

use crate::agent::{Agent, AgentConfig, AgentError, SubmitOutcome, WakeState};
use crate::anytype::{AnytypeServer, AnytypeState};
use crate::broker::capability::Defaults;
use crate::broker::capability::Mode;
use crate::broker::path::{self, Match, ResourcePath, Verb};
use crate::broker::{Broker, GrantAdmin, SystemClock};
use crate::broker::{BrokerError, GrantScope, GrantSpec, PendingApproval};
use crate::datadir::DataDir;
use crate::egress::SecretBinding;
use crate::export::{ExportError, ExportSummary};
use crate::ext::install::Installs;
use crate::mcp::{self, McpAuth, McpError, McpServer, McpState, McpStore};
use crate::policy::NoticeKind;
use crate::policy::PolicyError;
use crate::policy::PolicyStore;
use crate::runtime::RuntimeError;
use crate::secrets::{Credential, CredentialKind, CredentialState, SecretStore};
use crate::surfaces::SurfaceError;
use crate::ui::api::types::{UiAnytypeFind, UiAnytypeServerInput, UiMcpServerInput, UiMcpTool};
use crate::ui::api::types::{UiExtension, UiInbox, UiMcpServer, UiReview, UiSurface, UiToolView};
use crate::ui::ConvFeed;
use crate::waker::{
    capped, plan_with, Alert, Platform, WakePlan, AWAKE_CAP_MS, FAILED_RESUME_RETRY_MS,
    HEARTBEAT_MS, MAX_FAILED_RESUMES, WAKELOCK_CAP_MS,
};
use zeroize::Zeroizing;

/// The task id prefix of a surface link's approval ([`App::open_link`]): `ui-open:<16 hex>`.
pub const UI_OPEN_PREFIX: &str = "ui-open:";

/// Default [`AppConfig::tick`] (proposal).
pub const TICK: Duration = Duration::from_secs(30);
/// How soon a close for waiting on the user is tried again while a call is in flight (module doc
/// "Waiting on the user"); the plan is kept meanwhile.
const SUSPEND_RETRY: Duration = Duration::from_millis(200);
/// How long a close for waiting on the user waits for the runtime's fresh report
/// ([`Agent::wake_report`]) before it gives the close up (final review M1): it holds `boot_lock`
/// and the slot meanwhile, so an answer waits on it.
const SUSPEND_REPORT_TIMEOUT: Duration = Duration::from_secs(3);
/// How many fresh reports in a row may fail before a close for waiting on the user is given up
/// (final review M1); each failure is tried again after [`SUSPEND_RETRY`].
const SUSPEND_REPORT_TRIES: u32 = 5;
/// How often a resume is run again in a row while it returns [`AgentError::RuntimeRestarted`].
const RESUME_RETRIES: u32 = 3;
const LOG: &str = "pidroid::app";

pub struct AppConfig {
    pub agent: AgentConfig,
    pub platform: Arc<dyn Platform>,
    /// How often the plan is applied again while it runs the service (renewing the wakelock
    /// and moving the heartbeat alarm). Keep it well under [`AppConfig::heartbeat_ms`], or the
    /// alarm fires in a live process.
    pub tick: Duration,
    /// How far ahead (ms) the heartbeat alarm, and the backstop of an unsettled boot, are armed:
    /// [`HEARTBEAT_MS`] by default. The debug APK sets it lower (with a lower `tick`) in its jni
    /// init, so `kill_resume_via_alarm` waits ~10 s for the alarm instead of ~60 s.
    pub heartbeat_ms: u64,
    /// Where Kotlin stages attachments and shared files (`<no backup>/attachments-staging`, F3):
    /// [`App::import_attachment`] takes files directly inside it and nothing else. `None` (the
    /// default) refuses every import.
    pub attachments_staging: Option<std::path::PathBuf>,
    /// Where [`App::export_markdown`] stages a conversation's Markdown export
    /// (`<cache>/export`, [`crate::ui::export_md::EXPORT_STAGING_DIR`]; plan 2f Task 5): emptied
    /// before each export. `None` (the default) refuses every export.
    pub export_staging: Option<std::path::PathBuf>,
    /// Test-only: each boot waits for this gate before [`Agent::start`].
    #[cfg(feature = "test-hooks")]
    pub debug_boot_gate: Option<Arc<tokio::sync::Notify>>,
    /// Test-only: each close for waiting on the user waits for this gate before
    /// [`Agent::close`], as a slow close would.
    #[cfg(feature = "test-hooks")]
    pub debug_close_gate: Option<Arc<tokio::sync::Notify>>,
    /// Test-only: how long a close for waiting on the user waits for the runtime's fresh report
    /// instead of [`SUSPEND_REPORT_TIMEOUT`] (3 s).
    #[cfg(feature = "test-hooks")]
    pub debug_suspend_report_timeout: Option<Duration>,
    /// Test-only: the sign-in overrides (plan Decision 5). `None` keeps the build's own values.
    #[cfg(feature = "test-hooks")]
    pub debug_sign_in: Option<DebugSignIn>,
    /// Test-only: the CIMD URL an MCP sign-in presents instead of the build's
    /// [`MCP_CIMD_URL`]. `None` keeps the build's own.
    #[cfg(feature = "test-hooks")]
    pub debug_mcp_cimd_url: Option<String>,
    /// Test-only: an MCP sign-in's request timeout and per-client budget instead of 15 s and
    /// 60 s ([`crate::egress::auth_http::AuthHttp::with_mcp_timeouts`]).
    #[cfg(feature = "test-hooks")]
    pub debug_mcp_timeouts: Option<(Duration, Duration)>,
}

/// PiDroid's Client ID Metadata Document URL (MCP design D1): the build's
/// `PIDROID_MCP_CIMD_URL`, unset (and empty) meaning none, so MCP sign-ins use DCR. Set it only
/// once the owner hosts the document (owner item 1; `docs/release/checklist.md`).
const MCP_CIMD_URL: Option<&str> = match option_env!("PIDROID_MCP_CIMD_URL") {
    Some(v) if !v.is_empty() => Some(v),
    _ => None,
};

/// Test-only sign-in overrides (plan Decision 5, F4).
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Default)]
pub struct DebugSignIn {
    /// The ChatGPT `client_id` sent instead of [`crate::providers::oauth::SIWC_CLIENT_ID`]: the
    /// mock's `pidroid-test-client` (the debug APK and the desktop tests).
    pub client_id: Option<String>,
    /// The loopback port every method binds instead of its own (`0`: any free port). Only the
    /// desktop tests set it; the debug APK keeps SIWC on 1455 (F4).
    pub port: Option<u16>,
    /// How long a sign-in waits instead of [`crate::providers::oauth::SIGN_IN_TIMEOUT`].
    pub timeout: Option<Duration>,
}

impl AppConfig {
    /// A config with the default [`TICK`].
    pub fn new(agent: AgentConfig, platform: Arc<dyn Platform>) -> Self {
        Self {
            agent,
            platform,
            tick: TICK,
            heartbeat_ms: HEARTBEAT_MS,
            attachments_staging: None,
            export_staging: None,
            #[cfg(feature = "test-hooks")]
            debug_boot_gate: None,
            #[cfg(feature = "test-hooks")]
            debug_close_gate: None,
            #[cfg(feature = "test-hooks")]
            debug_suspend_report_timeout: None,
            #[cfg(feature = "test-hooks")]
            debug_sign_in: None,
            #[cfg(feature = "test-hooks")]
            debug_mcp_cimd_url: None,
            #[cfg(feature = "test-hooks")]
            debug_mcp_timeouts: None,
        }
    }

    /// How long a close for waiting on the user waits for the fresh report.
    fn suspend_report_timeout(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(t) = self.debug_suspend_report_timeout {
            return t;
        }
        SUSPEND_REPORT_TIMEOUT
    }

    /// The ChatGPT `client_id` a sign-in sends (C2; Decision 5 in test-hooks builds). Compiled
    /// out with the method itself (Decision 17, F17).
    #[cfg(any(feature = "test-hooks", pidroid_siwc))]
    pub(crate) fn sign_in_client_id(&self) -> String {
        #[cfg(feature = "test-hooks")]
        if let Some(id) = self
            .debug_sign_in
            .as_ref()
            .and_then(|d| d.client_id.clone())
        {
            return id;
        }
        crate::providers::oauth::SIWC_CLIENT_ID.to_owned()
    }

    /// No method of this build sends a `client_id`: Sign in with ChatGPT is compiled out
    /// (Decision 17, F17), and OpenRouter's has none.
    #[cfg(not(any(feature = "test-hooks", pidroid_siwc)))]
    pub(crate) fn sign_in_client_id(&self) -> String {
        String::new()
    }

    /// The loopback port a sign-in of a method whose own port is `own` binds (`0`: any).
    pub(crate) fn sign_in_port(&self, own: u16) -> u16 {
        #[cfg(feature = "test-hooks")]
        if let Some(p) = self.debug_sign_in.as_ref().and_then(|d| d.port) {
            return p;
        }
        own
    }

    /// The CIMD URL an MCP sign-in presents (design "Client identity" 2; D1): the test-hooks
    /// override, else [`MCP_CIMD_URL`].
    pub fn mcp_cimd_url(&self) -> Option<String> {
        #[cfg(feature = "test-hooks")]
        if let Some(url) = &self.debug_mcp_cimd_url {
            return Some(url.clone());
        }
        MCP_CIMD_URL.map(str::to_owned)
    }

    /// How long a sign-in waits for the browser.
    pub(crate) fn sign_in_timeout(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(t) = self.debug_sign_in.as_ref().and_then(|d| d.timeout) {
            return t;
        }
        crate::providers::oauth::SIGN_IN_TIMEOUT
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppStatus {
    /// Not booted: paused (by the user), or shut down.
    Paused,
    Starting,
    Running,
    /// The agent failed to start; [`App::app_opened`] tries again.
    Failed(String),
}

impl AppStatus {
    /// The status as the JNI status JSON and the `core status=` log line name it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Failed(_) => "failed",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("the agent is not running ({0:?})")]
    NotRunning(AppStatus),
    #[error(transparent)]
    Agent(AgentError),
    #[error(transparent)]
    Broker(#[from] BrokerError),
    #[error(transparent)]
    Policy(#[from] PolicyError),
    #[error(transparent)]
    Export(#[from] ExportError),
    #[error("bad /shared tree name {0:?}")]
    BadTreeName(String),
    #[error(transparent)]
    Surface(#[from] SurfaceError),
    /// An MCP server save the rules refuse (the user's text), or `mcp.json` unreadable.
    #[error(transparent)]
    Mcp(#[from] McpError),
    /// An argument from the UI was refused.
    #[error("invalid: {0}")]
    Invalid(String),
    /// The pre-update copy could not be put back ([`crate::backup`]); the text is the user's.
    #[error(transparent)]
    Backup(#[from] crate::backup::BackupError),
    /// A provider's credential cannot be removed from the Secrets page, only in Settings →
    /// Providers (`remove_provider_credential`).
    #[error("{0}")]
    ProviderKey(String),
    /// A custom provider save the rules refuse (the user's text), or `providers.json`
    /// unreadable.
    #[error(transparent)]
    Providers(#[from] crate::providers::custom::ProvidersError),
    /// A file of the user's configuration could not be read or written.
    #[error("io: {0}")]
    Io(String),
    /// An argument from the UI is over a cap (too many attachments).
    #[error("LimitExceeded: {0}")]
    LimitExceeded(String),
    /// No grant allows it (surface media): the capability.
    #[error("{0}")]
    Refused(String),
    /// The work failed; the message is for the user (a link no app opens, media that cannot
    /// be shown).
    #[error("{0}")]
    Failed(String),
    /// [`App::new_conversation`] with the conversation list full: nothing is created.
    #[error(
        "The chat list is full, so a new chat can't be started. Your existing chats still work."
    )]
    ChatListFull,
    /// The model a conversation (or, with `default`, a new conversation from the stored default)
    /// would run on cannot be used, for `reason` (spec "No silent fallback"): refused by
    /// [`App::new_conversation`], and before a conversation's input is admitted. The user picks
    /// another (UI code `model_unavailable`); nothing falls back. The text names no model: the
    /// id is runtime-reported, and this text shows in trusted chrome (final review #2).
    #[error("{}", model_unavailable_text(*.reason, *.default))]
    ModelUnavailable {
        model_id: String,
        default: bool,
        reason: UnavailableReason,
    },
}

/// Why a model cannot be used: the no-fallback checks, in the order they run (spec "No silent
/// fallback"; checks 0–2 in Rust, check 3 in the runtime).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnavailableReason {
    /// Check 0: no model is chosen (no stored default; a conversation without one).
    NoDefault,
    /// Check 3: pi-ai does not list the model (the runtime's `checkModel`).
    ModelGone,
    /// Check 2: the provider is not usable (a built-in without a key; a custom provider whose
    /// key or models are missing).
    NoKey,
    /// Check 1: the provider is no shipped built-in, no saved custom provider and no extension
    /// provider whose extension is on.
    ProviderRemoved,
    /// Check 2: the provider's sign-in expired (its refresh was refused).
    SignInExpired,
}

/// Checks 1 and 2 of the no-fallback order for provider `provider` (a runtime-reported or
/// stored id, untrusted: it only picks the refusal, C19): known in `reg`, else
/// [`UnavailableReason::ProviderRemoved`]; usable, else [`UnavailableReason::NoKey`].
pub(crate) fn provider_check(
    reg: &crate::providers::registry::Registry,
    provider: &str,
) -> Result<(), UnavailableReason> {
    if !crate::models::valid_provider_id(provider, reg) {
        return Err(UnavailableReason::ProviderRemoved);
    }
    if reg.is_expired(provider) {
        return Err(UnavailableReason::SignInExpired);
    }
    if !reg.usable().iter().any(|p| p == provider) {
        return Err(UnavailableReason::NoKey);
    }
    Ok(())
}

/// The model id of a runtime `ModelUnavailable: <id>` (a [valid](crate::models::valid_model_id) id only).
pub(crate) fn unavailable_model(m: &str) -> Option<&str> {
    m.strip_prefix("Error: ")
        .unwrap_or(m)
        .strip_prefix("ModelUnavailable: ")
        .filter(|id| crate::models::valid_model_id(id))
}

/// A runtime `ModelUnavailable: <id>` (check 3) as [`AppError::ModelUnavailable`] with
/// [`UnavailableReason::ModelGone`] (`default`: the stored default's model, else the
/// conversation's), and Rust's own refusal ([`AgentError::ModelUnavailable`]) as one; anything
/// else unchanged.
pub(crate) fn model_unavailable(e: AgentError, default: bool) -> AppError {
    match e {
        AgentError::Runtime(RuntimeError::Js(m)) => match unavailable_model(&m) {
            Some(id) => AppError::ModelUnavailable {
                model_id: id.to_owned(),
                default,
                reason: UnavailableReason::ModelGone,
            },
            None => AgentError::Runtime(RuntimeError::Js(m)).into(),
        },
        e => e.into(),
    }
}

/// The Copy table's required-picker reasons.
fn model_unavailable_text(reason: UnavailableReason, default: bool) -> &'static str {
    match (reason, default) {
        (UnavailableReason::NoDefault, _) => {
            "No default model yet. Choose a model for this conversation."
        }
        (UnavailableReason::ModelGone, true) => {
            "The default model is no longer available; choose another"
        }
        (UnavailableReason::ModelGone, false) => {
            "This conversation's model is no longer available; choose another"
        }
        (UnavailableReason::NoKey, true) => {
            "The default model's provider has no key. Add one in Settings → Providers, or choose \
             another model."
        }
        (UnavailableReason::NoKey, false) => {
            "This conversation's provider has no key. Add one in Settings → Providers, or choose \
             another model."
        }
        (UnavailableReason::ProviderRemoved, true) => {
            "The default model's provider was removed; choose another"
        }
        (UnavailableReason::ProviderRemoved, false) => {
            "This conversation's provider was removed; choose another model"
        }
        (UnavailableReason::SignInExpired, true) => {
            "The default model's provider needs you to sign in again."
        }
        (UnavailableReason::SignInExpired, false) => {
            "This conversation's provider needs you to sign in again."
        }
    }
}

/// An agent error as the app's: Rust's no-fallback refusal becomes
/// [`AppError::ModelUnavailable`], so every caller reports it alike.
impl From<AgentError> for AppError {
    fn from(e: AgentError) -> Self {
        match e {
            AgentError::ModelUnavailable {
                model_id,
                default,
                reason,
            } => AppError::ModelUnavailable {
                model_id,
                default,
                reason,
            },
            e => AppError::Agent(e),
        }
    }
}

impl AppError {
    /// The error as the UI shows it to the user: readable text for export failures and a
    /// stopped agent, a refused answer's own sentence, the `Display` text otherwise.
    pub fn user_message(&self) -> String {
        match self {
            Self::Export(e) => e.user_message(),
            Self::NotRunning(_) => "PiDroid is not running. Open it and try again.".into(),
            // The broker's sentence is for the card; "invalid grant:" is for logs.
            Self::Broker(crate::broker::BrokerError::InvalidGrant(m)) => m.clone(),
            Self::Io(_) | Self::Providers(crate::providers::custom::ProvidersError::Io(_)) => {
                "PiDroid could not read or save this setting. Try again.".into()
            }
            e => e.to_string(),
        }
    }
}

/// The Inbox's review cards and their notifications, as last read.
pub(crate) struct ReviewCards {
    /// The address of the extension store they were read from.
    pub store: usize,
    /// [`crate::ext::ExtensionStore::generation`] then.
    pub generation: u64,
    /// The saved values' bindings then, which the cards' secret lines tell of.
    pub bindings: Vec<crate::egress::SecretBinding>,
    /// Each card with the review it is of, oldest first.
    pub cards: Vec<(crate::review::Review, UiReview)>,
}

/// [`App::tool_views`]'s cache: the store's address, its generation and the views.
pub(crate) type ToolViewCache = (usize, u64, Arc<Vec<UiToolView>>);

pub struct App {
    pub(crate) cfg: AppConfig,
    pub(crate) agent: RwLock<Option<Agent>>,
    /// Home ([`App::watch_home`]): read by [`App::start`] and after every pin, unpin or data
    /// update.
    pub(crate) home: watch::Sender<Arc<Vec<UiSurface>>>,
    /// Held across each Home read and its publish, so an older read never replaces a newer.
    pub(crate) home_lock: Mutex<()>,
    /// Ticks whenever the UI slot entries may have changed: with every Home reload and every
    /// change of the extensions ([`App::watch_ui_slots`] recomputes on it).
    pub(crate) slots_tick: watch::Sender<u64>,
    /// The extensions' load order the running agent last reported, kept for reading slots
    /// while no agent runs.
    pub(crate) slot_order: Mutex<Vec<String>>,
    /// The dialogs (ask ids) whose answer the runtime is taking: the slots and the Inbox keep showing them.
    pub(crate) answering: Mutex<BTreeSet<String>>,
    /// The conversation feed ([`App::watch_conversation`], [`App::watch_live`]); outlives
    /// agent restarts.
    pub(crate) feed: Arc<ConvFeed>,
    /// The request ids of the composer sends this process is waiting to see admitted ([`App::begin_send`]).
    pub(crate) sending: std::sync::Mutex<std::collections::HashSet<String>>,
    /// The Inbox ([`App::watch_inbox`]): recomputed on every approval or notice change while
    /// the agent runs, empty otherwise.
    pub(crate) inbox: watch::Sender<Arc<UiInbox>>,
    /// Held across each Inbox publish; holds the alerts last given to [`Platform::asks`].
    pub(crate) inbox_lock: Mutex<Option<Vec<Alert>>>,
    /// What the Inbox says of each update's carried-over changes, read once per notice.
    pub(crate) changed_counts: crate::ui::inbox::ChangedCounts,
    /// The installed extensions ([`App::watch_extensions`]): reread on every change of the
    /// running agent's extension store; the last list stays while the agent is stopped.
    pub(crate) installed: watch::Sender<Arc<Vec<UiExtension>>>,
    /// The skills for Settings ([`App::watch_skills`]): each running agent's
    /// ([`crate::skills::Skills::watch`]); the last list stays while the agent is stopped.
    pub(crate) skills: watch::Sender<Arc<Vec<crate::ui::api::types::UiSkill>>>,
    /// The skills the built-in found but does not list ([`App::watch_skill_problems`]),
    /// forwarded as [`App::skills`] is.
    pub(crate) skill_problems: watch::Sender<Arc<Vec<String>>>,
    /// Bumped by [`App::shutdown`]: a skill fetch waiting on a remote server ends at once,
    /// so it never holds the agent's slot against a shutdown.
    pub(crate) stop_fetches: watch::Sender<u64>,
    /// The MCP servers for Settings ([`App::watch_mcp_servers`]): published by every
    /// [`App::mcp_servers`] read and every save or removal.
    pub(crate) mcp_servers: watch::Sender<Arc<Vec<UiMcpServer>>>,
    /// What Rust knows of the MCP servers while the process runs.
    pub(crate) mcp_state: Arc<McpState>,
    /// Each published server's sign-in need as its stored credential says it (P6), before
    /// [`McpState::auth_state`] is applied: the state lines follow both ([`McpView::apply`]).
    mcp_stored_needs: Mutex<std::collections::HashMap<String, Option<String>>>,
    /// The spool last made for a diff of a version of PiDroid's own code, by what it is of ([`App::diff_spool`]).
    pub(crate) version_diff: std::sync::Mutex<Option<(crate::ui::api::types::UiDiffOf, String)>>,
    /// The Inbox's review cards: reread only when the store changed.
    pub(crate) proposals: Mutex<Option<ReviewCards>>,
    /// The tool views ([`App::tool_views`]) and the store change they were read at, as
    /// `proposals`.
    pub(crate) tool_views: Mutex<Option<ToolViewCache>>,
    /// This app, for the tasks it spawns from `&self`.
    pub(crate) me: Weak<App>,
    /// The installs of extensions with packages under way.
    pub(crate) installs: Installs,
    /// The slot's agent's [`Agent::wake_state`]; `None` while the slot is empty, except while
    /// suspended, when it holds the closed agent's last report.
    wake: Mutex<Option<watch::Receiver<WakeState>>>,
    /// The slot's agent's approval changes ([`Agent::broker_changes`]), for the waiting check.
    approvals: Mutex<Option<watch::Receiver<u64>>>,
    /// A close for waiting on the user is under way or due again (module doc "Waiting on the
    /// user"): the plan is kept until it ends.
    suspending: AtomicBool,
    /// The agent was closed while it waited only on the user; the next wake reopens it.
    suspended: AtomicBool,
    /// Fresh reports in a row a close for waiting on the user could not get (an error).
    report_failures: AtomicU32,
    /// A close for waiting on the user given up because the runtime gave no fresh report
    /// (final review M1): the approval change count and the wake state it was given up at. No
    /// close is tried again until either changes, a UI attaches or the agent boots again.
    suspend_given_up: Mutex<Option<(u64, WakeState)>>,
    status: watch::Sender<AppStatus>,
    paused: AtomicBool,
    /// The awake cap state (module doc), guarded together.
    awake: Mutex<AwakeCap>,
    /// Whether a UI is attached (the app process is in the foreground).
    ui_visible: AtomicBool,
    /// Resume failures in a row (module doc), and, once they reach [`MAX_FAILED_RESUMES`],
    /// when the alarm tries again.
    failed_resumes: Mutex<(u32, Option<u64>)>,
    last_plan: Mutex<Option<WakePlan>>,
    boot_ms: Mutex<Option<f64>>,
    /// Serializes boots, key stores, provider and MCP changes, and shutdowns.
    pub(crate) boot_lock: tokio::sync::Mutex<()>,
    /// Serializes [`App::open_conversation`]s: the feed's selection and the agent's change
    /// together, in call order.
    pub(crate) select_lock: tokio::sync::Mutex<()>,
    /// Serializes plan applications, so each report compares with the plan applied before.
    apply_lock: tokio::sync::Mutex<()>,
    /// Set while a resume runs (single flight).
    resuming: AtomicBool,
    /// Set until the boot settles (module doc): only plans that run the service are applied.
    unsettled: AtomicBool,
    resume_calls: AtomicU32,
    /// Bumped on every status change, so the waker task applies a fresh plan.
    kick: watch::Sender<()>,
    /// The runtime `start` ran on; resumes are spawned there.
    rt: OnceLock<tokio::runtime::Handle>,
    /// The task id of the one surface link approval outstanding ([`App::open_link`]).
    pub(crate) ui_open: Mutex<Option<String>>,
    /// The one running sign-in (C14; `ui/signin.rs`), until it ends.
    pub(crate) sign_in: Mutex<Option<Arc<crate::signin::session::SignInSession>>>,
    /// Serializes sign-in starts, so a start ends the running sign-in before it binds.
    pub(crate) sign_in_start: tokio::sync::Mutex<()>,
    /// The MCP sign-in start under way, until its session exists: notified to cancel it (P8,
    /// [`App::cancel_mcp_sign_in_start`]).
    pub(crate) mcp_start_cancel: Mutex<Option<Arc<tokio::sync::Notify>>>,
    /// The sign-in HTTP client (Decision 2): every token exchange, and the refresher's.
    pub(crate) auth_http: Arc<crate::egress::auth_http::AuthHttp>,
    /// Test-only: the next resume panics ([`App::debug_panic_next_resume`]).
    #[cfg(feature = "test-hooks")]
    panic_next_resume: AtomicBool,
    /// Test-only: this many next resumes fail with `BadResult` ([`App::debug_fail_next_resumes`]).
    #[cfg(feature = "test-hooks")]
    fail_next_resumes: AtomicU32,
    /// Test-only: closes for waiting on the user that have returned
    /// ([`App::debug_suspend_closes`]).
    #[cfg(feature = "test-hooks")]
    suspend_closes: AtomicU32,
    /// Test-only: this many next fresh reports for a close for waiting on the user fail
    /// ([`App::debug_fail_next_wake_reports`]).
    #[cfg(feature = "test-hooks")]
    fail_next_wake_reports: AtomicU32,
    /// Test-only: the next fresh report for a close for waiting on the user never resolves
    /// ([`App::debug_hang_next_wake_report`]).
    #[cfg(feature = "test-hooks")]
    hang_next_wake_report: AtomicBool,
    /// Test-only: the next close for waiting on the user panics before [`Agent::close`]
    /// ([`App::debug_panic_next_close`]).
    #[cfg(feature = "test-hooks")]
    panic_next_close: AtomicBool,
}

/// The awake cap's state ([`App`] module doc).
#[derive(Default)]
struct AwakeCap {
    /// When the current window started: the wake turned active with no UI attached.
    since_ms: Option<u64>,
    /// The cap paused the work.
    paused: bool,
    /// The pause's `AwakePaused` notice, dismissed when the pause clears.
    notice: Option<i64>,
}

impl App {
    pub fn new(mut cfg: AppConfig) -> Arc<Self> {
        cfg.agent.ext_commands =
            crate::ui_runs::ExtCommands::stored(cfg.agent.data_dir.join("ext-commands.json"));
        let slot_order = cfg.agent.ext_commands.load_order();
        // Shared with every agent this app starts (and so with its egress).
        let mcp_state = cfg.agent.mcp.clone();
        #[cfg(feature = "test-hooks")]
        let dns_overrides = cfg.agent.debug_dns_overrides.clone();
        #[cfg(not(feature = "test-hooks"))]
        let dns_overrides = Vec::new();
        let auth_http = crate::egress::auth_http::AuthHttp::new(
            cfg.agent.origin_rewrites.clone(),
            dns_overrides,
        );
        #[cfg(feature = "test-hooks")]
        let auth_http = match cfg.debug_mcp_timeouts {
            Some((request, budget)) => auth_http.with_mcp_timeouts(request, budget),
            None => auth_http,
        };
        let auth_http = Arc::new(auth_http);
        let ext_commands = cfg.agent.ext_commands.clone();
        let app = Arc::new_cyclic(|me| Self {
            cfg,
            agent: RwLock::new(None),
            home: watch::Sender::new(Arc::new(Vec::new())),
            home_lock: Mutex::new(()),
            slots_tick: watch::Sender::new(0),
            slot_order: Mutex::new(slot_order),
            answering: Mutex::default(),
            feed: Arc::new(ConvFeed::default()),
            inbox: watch::Sender::new(Arc::new(UiInbox::default())),
            inbox_lock: Mutex::new(None),
            changed_counts: Default::default(),
            installed: watch::Sender::new(Arc::new(Vec::new())),
            sending: std::sync::Mutex::default(),
            skills: watch::Sender::new(Arc::new(Vec::new())),
            skill_problems: watch::Sender::new(Arc::new(Vec::new())),
            stop_fetches: watch::Sender::new(0),
            mcp_servers: watch::Sender::new(Arc::new(Vec::new())),
            mcp_state,
            mcp_stored_needs: Mutex::new(std::collections::HashMap::new()),
            version_diff: Default::default(),
            proposals: Mutex::new(None),
            tool_views: Mutex::new(None),
            me: me.clone(),
            installs: Installs::default(),
            wake: Mutex::new(None),
            approvals: Mutex::new(None),
            suspending: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            report_failures: AtomicU32::new(0),
            suspend_given_up: Mutex::new(None),
            status: watch::Sender::new(AppStatus::Paused),
            paused: AtomicBool::new(false),
            awake: Mutex::new(AwakeCap::default()),
            ui_visible: AtomicBool::new(false),
            failed_resumes: Mutex::new((0, None)),
            last_plan: Mutex::new(None),
            boot_ms: Mutex::new(None),
            boot_lock: tokio::sync::Mutex::new(()),
            apply_lock: tokio::sync::Mutex::new(()),
            select_lock: tokio::sync::Mutex::new(()),
            resuming: AtomicBool::new(false),
            unsettled: AtomicBool::new(true),
            resume_calls: AtomicU32::new(0),
            kick: watch::Sender::new(()),
            rt: OnceLock::new(),
            ui_open: Mutex::new(None),
            sign_in: Mutex::new(None),
            sign_in_start: tokio::sync::Mutex::new(()),
            mcp_start_cancel: Mutex::new(None),
            auth_http,
            #[cfg(feature = "test-hooks")]
            panic_next_resume: AtomicBool::new(false),
            #[cfg(feature = "test-hooks")]
            fail_next_resumes: AtomicU32::new(0),
            #[cfg(feature = "test-hooks")]
            suspend_closes: AtomicU32::new(0),
            #[cfg(feature = "test-hooks")]
            fail_next_wake_reports: AtomicU32::new(0),
            #[cfg(feature = "test-hooks")]
            hang_next_wake_report: AtomicBool::new(false),
            #[cfg(feature = "test-hooks")]
            panic_next_close: AtomicBool::new(false),
        });
        // A page reads the command labels again on each `watch_extensions` event, so a
        // change of the list republishes the installed extensions.
        let me = app.me.clone();
        ext_commands.on_change(move || {
            if let Some(app) = me.upgrade() {
                app.installed.send_modify(|_| {});
            }
        });
        app
    }

    /// The process started. Loads Home first ([`App::watch_home`]), before any boot.
    /// `paused` (the user stopped the agent): applies [`WakePlan::OFF`] and does not boot.
    /// Otherwise boots the agent and wakes it.
    pub async fn start(self: &Arc<Self>, paused: bool) -> AppStatus {
        self.reload_home();
        if self.rt.set(tokio::runtime::Handle::current()).is_ok() {
            self.spawn_waker();
            self.spawn_mcp_states();
            // Settings' Anytype actions work before any agent starts.
            self.configure_anytype();
        }
        self.paused.store(paused, Ordering::SeqCst);
        if paused {
            // Paused is decided: the plan (off) applies.
            self.unsettled.store(false, Ordering::SeqCst);
            if self.agent.read().await.is_none() {
                self.set_status(AppStatus::Paused);
            }
            self.reapply().await;
            let status = self.status();
            log::info!(target: LOG, "core status={} (start)", status.name());
            return status;
        }
        self.boot().await;
        self.wake();
        let status = self.status();
        log::info!(target: LOG, "core status={} (start)", status.name());
        status
    }

    /// The alarm fired: wakes the agent, unless paused, and applies the plan again (the
    /// platform started the service for the alarm; the plan stops it if nothing is due, also
    /// while paused or `Failed`). Before [`App::start`] it does nothing: `start` wakes the
    /// agent and applies a plan itself.
    ///
    /// Under the awake cap's pause (and no user Stop) an alarm at or past the must-fire time
    /// ([`WakeState::alarm_at_ms`]) is the schedule's: it clears the pause as
    /// [`App::keep_going`] does, then wakes the agent.
    pub fn alarm(self: &Arc<Self>) {
        let Some(rt) = self.rt.get() else {
            self.wake();
            return;
        };
        let app = self.clone();
        if self.schedule_alarm_due() {
            rt.spawn(async move {
                if app.clear_awake_pause().await {
                    app.wake();
                }
                app.reapply().await;
            });
            return;
        }
        self.wake();
        rt.spawn(async move {
            app.reapply().await;
        });
    }

    /// Whether the awake cap's pause holds (without a user Stop) and the runtime's must-fire
    /// alarm is due.
    fn schedule_alarm_due(&self) -> bool {
        if self.paused.load(Ordering::SeqCst) || !self.awake.lock().unwrap().paused {
            return false;
        }
        let now = self.cfg.agent.clock.now_ms();
        let alarm = self
            .wake
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|rx| rx.borrow().alarm_at_ms);
        alarm.is_some_and(|at| at <= now)
    }

    /// The user opened the app: unpauses (a user Stop and the awake cap's pause), boots the
    /// agent if it is not running (from `Paused` or `Failed`) and wakes it. The
    /// app is visible from now on ([`App::set_ui_visible`]).
    pub async fn app_opened(self: &Arc<Self>) -> AppStatus {
        self.paused.store(false, Ordering::SeqCst);
        self.ui_visible.store(true, Ordering::SeqCst);
        *self.failed_resumes.lock().unwrap() = (0, None);
        if !self.clear_awake_pause().await {
            // No pause in Rust, but a runtime may still hold one whose clearing call was lost
            // (a restart raced it): unpausing is idempotent.
            let _apply = self.apply_lock.lock().await;
            if let Some(agent) = self.agent.read().await.as_ref() {
                if let Err(e) = agent.set_scheduling_paused(false).await {
                    log::error!(target: LOG, "unpausing the runtime's scheduling: {e}");
                }
            }
        }
        self.boot().await;
        self.wake();
        self.reapply().await;
        self.status()
    }

    /// Tries the boot again when it failed (the first-build screen's **Retry**): from `Failed`
    /// only, boots the agent and wakes it. In any other status it changes nothing, so a stray
    /// call cannot unpause, mark the UI visible or reset the resume counter as
    /// [`App::app_opened`] does.
    pub async fn retry_boot(self: &Arc<Self>) -> AppStatus {
        if !matches!(self.status(), AppStatus::Failed(_)) {
            return self.status();
        }
        self.boot().await;
        if matches!(self.status(), AppStatus::Running) {
            self.wake();
            self.reapply().await;
        }
        self.status()
    }

    /// The user tapped **Keep going** on the awake cap's notification: clears that pause
    /// (only that one; a user Stop stays), wakes the agent and starts a new window. Without a
    /// pause it changes nothing.
    pub async fn keep_going(self: &Arc<Self>) {
        if self.clear_awake_pause().await {
            self.wake();
            self.reapply().await;
        }
    }

    /// Whether a UI is attached: Android reports the app process entering (`true`) and
    /// leaving (`false`) the foreground. Work with a UI attached is never capped; the window
    /// starts when the UI goes away. Returns at once.
    pub fn set_ui_visible(&self, visible: bool) {
        if self.ui_visible.swap(visible, Ordering::SeqCst) != visible {
            if visible {
                *self.suspend_given_up.lock().unwrap() = None;
            }
            self.kick.send_replace(());
            // An agent closed while it waited on the user reopens for the UI.
            if visible && self.suspended.load(Ordering::SeqCst) {
                if let Some(app) = self.me.upgrade() {
                    app.wake();
                }
            }
        }
    }

    /// Ends the awake cap's pause, if there is one: removes its notification and dismisses
    /// its notice. Returns whether there was one. Holds `apply_lock`, so it never runs while
    /// [`App::awake_cap`] is pausing.
    async fn clear_awake_pause(&self) -> bool {
        let _apply = self.apply_lock.lock().await;
        let notice = {
            let mut cap = self.awake.lock().unwrap();
            if !std::mem::take(&mut cap.paused) {
                return false;
            }
            cap.since_ms = None;
            cap.notice.take()
        };
        log::info!(target: LOG, "awake cap: pause cleared");
        self.cfg.platform.awake_paused(false);
        // The waker task stopped ticking with the OFF plan.
        self.kick.send_replace(());
        if let Some(agent) = self.agent.read().await.as_ref() {
            if let Err(e) = agent.set_scheduling_paused(false).await {
                log::error!(target: LOG, "unpausing the runtime's scheduling: {e}");
            }
            if let Some(id) = notice {
                if let Err(e) = agent.dismiss_notice(id) {
                    log::error!(target: LOG, "dismissing the awake notice: {e}");
                }
            }
        }
        true
    }

    pub fn status(&self) -> AppStatus {
        self.status.borrow().clone()
    }

    /// The load of PiDroid's JavaScript ([`crate::jsbuild::JsStatusHub`]): what the first-build
    /// screen shows. A failed start leaves it `Failed`; [`App::retry_boot`] tries again.
    pub fn js_status(&self) -> crate::jsbuild::JsStatusHub {
        self.cfg.agent.js_status.clone()
    }

    /// The status, as it changes.
    pub fn watch_status(&self) -> watch::Receiver<AppStatus> {
        self.status.subscribe()
    }

    /// The plan applied last.
    pub fn last_plan(&self) -> Option<WakePlan> {
        *self.last_plan.lock().unwrap()
    }

    /// How long the last [`Agent::start`] took, in ms.
    pub fn boot_ms(&self) -> Option<f64> {
        *self.boot_ms.lock().unwrap()
    }

    /// Submits `text` to the conversation shown ([`App::selected_conversation`], or the one
    /// [`App::open_conversation`] asked for; before any push, the one the agent shows; never
    /// root) and waits until it is answered or that conversation parks.
    pub async fn submit(&self, text: &str, request_id: &str) -> Result<SubmitOutcome, AppError> {
        self.submit_with(None, text, request_id, &[], None, None, None)
            .await
    }

    /// [`App::submit`] to `conversation` (`None`: the one shown, as [`App::submit`]; root or an
    /// empty id is `Invalid`) with `attachments`, which must be in the target conversation's own
    /// directory ([`crate::ui::attachments::check_attachments`]), `skill`, a skill chosen in
    /// the composer, and `template`, a prompt template picked there
    /// ([`crate::agent::Agent::submit_input`]). The target is read once
    /// ([`App::resolve_target`], preflight P1): the check and the submission name the same one.
    pub(crate) async fn submit_with(
        &self,
        conversation: Option<&str>,
        text: &str,
        request_id: &str,
        attachments: &[String],
        skill: Option<&str>,
        template: Option<&str>,
        admitted: Option<crate::agent::Admitted<'_>>,
    ) -> Result<SubmitOutcome, AppError> {
        // New input reopens an agent closed while it waited on the user.
        let (slot, reopened) = self.slot_reopened().await;
        if reopened {
            if let Some(app) = self.me.upgrade() {
                app.wake();
            }
        }
        let agent = self.running(&slot)?;
        let target = match conversation {
            Some(id) => Self::visible_target(id)?,
            None => self.resolve_target(agent)?,
        };
        crate::ui::attachments::check_attachments(&self.vfs_root(), &target, attachments)?;
        // What is sent shows at the newest end.
        self.show_latest_of(&target);
        agent
            .submit_reporting(
                text,
                request_id,
                Some(&target),
                attachments,
                skill,
                template,
                admitted,
            )
            .await
            .map_err(|e| model_unavailable(e, false))
    }

    /// Stop for conversation `conversation_id` ([`crate::agent::Agent::stop_turn`]): its work is
    /// aborted, and the runtime is discarded if its turn has not ended within about 10 s.
    /// Its extension runs end too. An idle conversation loses nothing. [`AppError::NotRunning`]
    /// without a runtime.
    pub async fn stop_turn(
        &self,
        conversation_id: &str,
    ) -> Result<crate::agent::StopOutcome, AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.stop_turn(conversation_id).await?)
    }

    pub async fn pending_approvals(&self) -> Result<Vec<PendingApproval>, AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.approvals().pending()?)
    }

    pub async fn grant(&self, spec: GrantSpec) -> Result<i64, AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.grants().set(spec)?)
    }

    /// Revokes every grant of `verb` whose path lies at or below `prefix` (segment-wise, as a
    /// prefix grant covers), and returns how many there were. Forgetting a `/shared` tree uses
    /// it, so no grant outlives its tree.
    pub async fn revoke_prefix(
        &self,
        verb: Verb,
        prefix: &ResourcePath,
    ) -> Result<usize, AppError> {
        let slot = self.slot().await;
        let admin = self.running(&slot)?.grants();
        let mut n = 0;
        for g in admin.list()? {
            if g.verb == verb && path::covers(prefix, Match::Prefix, &g.path) {
                admin.revoke(g.id)?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// The user picked `/shared` tree `name`: an `always` allow grant of `read
    /// /fs/shared/<name>`, prefix. Rust decides freshness: if that read grant already exists
    /// (a re-pick of a registered tree), every grant is kept and its id returned. Otherwise every
    /// `/shared` grant (read and write) at or below the tree is revoked first, so a name reused
    /// after a forget, or registered by Kotlin but never granted (a crash in between), never
    /// inherits an old tree's grants. Returns the read grant's id.
    pub async fn add_shared_tree(&self, name: &str) -> Result<i64, AppError> {
        let prefix = tree_prefix(name)?;
        let existing = {
            let slot = self.slot().await;
            self.running(&slot)?
                .grants()
                .list()?
                .into_iter()
                .find(|g| {
                    g.verb == Verb::Read
                        && g.path == prefix
                        && g.matching == Match::Prefix
                        && g.mode == Mode::Allow
                })
                .map(|g| g.id)
        };
        if let Some(id) = existing {
            return Ok(id);
        }
        for verb in [Verb::Read, Verb::Write] {
            self.revoke_prefix(verb, &prefix).await?;
        }
        self.grant(GrantSpec {
            verb: Verb::Read,
            path: prefix,
            matching: Match::Prefix,
            mode: Mode::Allow,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .await
    }

    /// Forgetting `/shared` tree `name`: revokes every grant (read and write) at or below
    /// `/fs/shared/<name>`; returns how many there were.
    pub async fn forget_shared_tree(&self, name: &str) -> Result<usize, AppError> {
        let prefix = tree_prefix(name)?;
        let mut n = 0;
        for verb in [Verb::Read, Verb::Write] {
            n += self.revoke_prefix(verb, &prefix).await?;
        }
        Ok(n)
    }

    pub async fn export(&self, out: &Path, passphrase: &str) -> Result<ExportSummary, AppError> {
        self.export_with(out, passphrase, false).await
    }

    /// [`App::export`], with the user's credentials in the archive when `include_keys`.
    pub async fn export_with(
        &self,
        out: &Path,
        passphrase: &str,
        include_keys: bool,
    ) -> Result<ExportSummary, AppError> {
        let slot = self.slot().await;
        Ok(self
            .running(&slot)?
            .export_with(out, passphrase, include_keys)
            .await?)
    }

    /// Closes the agent ([`Agent::close`], bounded by [`AgentConfig::close_timeout`]) once the
    /// calls in flight have returned, then applies [`WakePlan::OFF`]; later calls get
    /// [`AppError::NotRunning`]. The slot is emptied even when the close fails.
    ///
    /// The wait for calls in flight is bounded by `close_timeout` too. Past it, the agent is
    /// left in the slot unclosed, the status becomes `Failed`, [`WakePlan::OFF`] is applied and
    /// the result is [`AgentError::CloseTimeout`]: the restore path kills the process next.
    ///
    /// A running sign-in ends first, as a cancel does (`ui/signin.rs`).
    pub async fn shutdown(&self) -> Result<(), AppError> {
        // A sign-in ends first: its listener closes and the end is audited (which takes
        // `boot_lock`). An exchange already sent still finishes on its own task. An MCP start
        // still finding the server's sign-in page is cancelled.
        self.cancel_mcp_sign_in_start();
        self.end_sign_in().await;
        let _boot = self.boot_lock.lock().await;
        let bound = self.cfg.agent.close_timeout;
        self.stop_fetches.send_modify(|n| *n = n.wrapping_add(1));
        let Ok(mut slot) = tokio::time::timeout(bound, self.agent.write()).await else {
            *self.wake.lock().unwrap() = None;
            self.set_status(AppStatus::Failed("shutdown timed out".into()));
            self.reapply().await;
            return Err(AgentError::CloseTimeout("calls in flight did not finish".into()).into());
        };
        let agent = slot.take();
        drop(slot);
        *self.wake.lock().unwrap() = None;
        *self.approvals.lock().unwrap() = None;
        self.suspended.store(false, Ordering::SeqCst);
        self.stop_installs().await;
        let closed = match agent {
            Some(agent) => agent.close().await,
            None => Ok(()),
        };
        self.set_status(AppStatus::Paused);
        self.reapply().await;
        Ok(closed?)
    }

    /// Ends the installs under way, which hold parts of the agent being closed. Each review stays applying, and the
    /// next start returns it to waiting. The caller has taken the agent out of the slot.
    async fn stop_installs(&self) {
        let bound = self.cfg.agent.close_timeout;
        if tokio::time::timeout(bound, self.installs.stop_all())
            .await
            .is_err()
        {
            log::error!(target: LOG, "an install did not end within {bound:?}");
        }
    }

    /// Test-only: how often [`Agent::resume`] was called, retries included.
    #[cfg(feature = "test-hooks")]
    pub fn debug_resume_calls(&self) -> u32 {
        self.resume_calls.load(Ordering::SeqCst)
    }

    /// Test-only: the next resume panics after counting itself.
    #[cfg(feature = "test-hooks")]
    pub fn debug_panic_next_resume(&self) {
        self.panic_next_resume.store(true, Ordering::SeqCst);
    }

    /// Test-only: the next `n` resumes fail with [`AgentError::BadResult`] (counted, without
    /// calling the runtime).
    #[cfg(feature = "test-hooks")]
    pub fn debug_fail_next_resumes(&self, n: u32) {
        self.fail_next_resumes.store(n, Ordering::SeqCst);
    }

    /// Test-only: the awake cap pauses the work now, as if its window had run out (the
    /// emulator's `keep_going_resumes`). Nothing happens while already paused.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_awake_pause(&self) {
        {
            let _apply = self.apply_lock.lock().await;
            if !self.awake.lock().unwrap().paused {
                self.enter_awake_pause().await;
            }
        }
        self.reapply().await;
    }

    /// Test-only: whether the agent is closed because it waited only on the user (module doc
    /// "Waiting on the user").
    #[cfg(feature = "test-hooks")]
    pub fn debug_suspended(&self) -> bool {
        self.suspended.load(Ordering::SeqCst)
    }

    /// Test-only: how many closes for waiting on the user have returned ([`Agent::close`]
    /// finished); counted after the close, unlike [`App::debug_suspended`].
    #[cfg(feature = "test-hooks")]
    pub fn debug_suspend_closes(&self) -> u32 {
        self.suspend_closes.load(Ordering::SeqCst)
    }

    /// Test-only: the next close for waiting on the user panics, after the agent left the slot
    /// and before [`Agent::close`].
    #[cfg(feature = "test-hooks")]
    pub fn debug_panic_next_close(&self) {
        self.panic_next_close.store(true, Ordering::SeqCst);
    }

    /// Test-only: a user Stop on a running app. A real one only exists as a process start with
    /// `paused` ([`App::start`]); this sets the same flag and applies the plan.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_user_stop(&self) {
        self.paused.store(true, Ordering::SeqCst);
        self.reapply().await;
    }

    /// Test-only: the next `n` fresh reports a close for waiting on the user asks for
    /// ([`Agent::wake_report`]) fail with [`AgentError::BadResult`], without calling the runtime.
    #[cfg(feature = "test-hooks")]
    pub fn debug_fail_next_wake_reports(&self, n: u32) {
        self.fail_next_wake_reports.store(n, Ordering::SeqCst);
    }

    /// Test-only: how many of the failures [`App::debug_fail_next_wake_reports`] set are left.
    #[cfg(feature = "test-hooks")]
    pub fn debug_wake_report_failures_left(&self) -> u32 {
        self.fail_next_wake_reports.load(Ordering::SeqCst)
    }

    /// Test-only: the next fresh report a close for waiting on the user asks for never resolves,
    /// as a runtime that never answers.
    #[cfg(feature = "test-hooks")]
    pub fn debug_hang_next_wake_report(&self) {
        self.hang_next_wake_report.store(true, Ordering::SeqCst);
    }

    /// Test-only: runs `f` on the running agent.
    #[cfg(feature = "test-hooks")]
    pub async fn with_agent<T>(&self, f: impl AsyncFnOnce(&Agent) -> T) -> Result<T, AppError> {
        let slot = self.agent.read().await;
        Ok(f(self.running(&slot)?).await)
    }

    /// Test-only: runs `f` on the agent as the App's own calls reach it, reopening an agent the
    /// App closed while waiting on the user ([`App::with_agent`] shows a suspended agent as none).
    #[cfg(feature = "test-hooks")]
    pub async fn with_agent_reopened<T>(
        &self,
        f: impl AsyncFnOnce(&Agent) -> T,
    ) -> Result<T, AppError> {
        let slot = self.slot().await;
        Ok(f(self.running(&slot)?).await)
    }

    /// The app's own handle, for work it spawns.
    pub(crate) fn arc(&self) -> Option<Arc<App>> {
        self.me.upgrade()
    }

    pub(crate) fn running<'a>(&self, slot: &'a Option<Agent>) -> Result<&'a Agent, AppError> {
        slot.as_ref()
            .ok_or_else(|| AppError::NotRunning(self.status()))
    }

    fn set_status(&self, status: AppStatus) {
        if !matches!(status, AppStatus::Starting | AppStatus::Running) {
            self.unsettled.store(false, Ordering::SeqCst);
        }
        let running = status == AppStatus::Running;
        let changed = self.status.send_if_modified(|cur| {
            if *cur == status {
                return false;
            }
            log::info!(target: LOG, "core status={}", status.name());
            *cur = status;
            true
        });
        if changed {
            self.kick.send_replace(());
            if !running {
                self.clear_inbox();
            }
        }
    }

    async fn boot(&self) -> AppStatus {
        let _boot = self.boot_lock.lock().await;
        self.boot_locked().await
    }

    /// Starts the agent unless one runs; the caller holds `boot_lock`.
    /// A `Failed` agent still in the slot is closed first ([`App::clear_failed`]); if that
    /// cannot be done in time, the status stays `Failed` and nothing boots.
    pub(crate) async fn boot_locked(&self) -> AppStatus {
        if !self.clear_failed().await || self.agent.read().await.is_some() {
            return self.status();
        }
        // Reopening an agent closed while it waited on the user (module doc): the status stays
        // `Running`, so the Inbox and its notifications stay, and the plan applies throughout.
        let reopening = self.suspended.load(Ordering::SeqCst);
        if reopening {
            log::info!(target: LOG, "waiting on the user: reopening the agent");
        } else {
            self.unsettled.store(true, Ordering::SeqCst);
            self.set_status(AppStatus::Starting);
        }
        #[cfg(feature = "test-hooks")]
        if let Some(gate) = &self.cfg.debug_boot_gate {
            gate.notified().await;
        }
        let t0 = Instant::now();
        // The new runtime shows the conversation the UI showed last (if it still exists).
        let mut cfg = self.cfg.agent.clone();
        cfg.conversation = self.submit_target();
        // The agent's sign-in refresher posts through the app's client and runs each refresh
        // on the core runtime, which outlives the agent (F3).
        cfg.auth_http = Some(self.auth_http.clone());
        cfg.core_runtime = Some(
            self.rt
                .get()
                .cloned()
                .unwrap_or_else(tokio::runtime::Handle::current),
        );
        let started = Agent::start(cfg).await;
        let mut inbox_changes = None;
        *self.boot_ms.lock().unwrap() = Some(t0.elapsed().as_secs_f64() * 1000.0);
        let status = match started {
            Ok(agent) => {
                *self.suspend_given_up.lock().unwrap() = None;
                *self.wake.lock().unwrap() = Some(agent.wake_state());
                *self.approvals.lock().unwrap() = Some(agent.broker_changes());
                self.feed.forward(
                    agent.ui_window(),
                    self.feed.next_generation(),
                    agent.selected_conversation(),
                );
                self.feed.forward_list(
                    agent.watch_conversations(),
                    agent.run_input_changes(),
                    self.cfg.agent.data_dir.join("policy").join("policy.db"),
                );
                self.forward_skills(agent.skills().watch(), agent.skills().watch_problems());
                inbox_changes = Some((
                    agent.broker_changes(),
                    agent.notice_changes(),
                    agent.surfaces().changes(),
                    agent.extension_changes(),
                    agent.skills().proposal_changes(),
                    agent.secret_changes(),
                    agent.source_proposals().subscribe(),
                    agent.run_input_changes(),
                    agent.wake_state(),
                ));
                // A new agent is never paused: a notice an earlier process left is stale.
                match agent.notices() {
                    Ok(list) => {
                        for n in list.iter().filter(|n| n.kind == NoticeKind::AwakePaused) {
                            if let Err(e) = agent.dismiss_notice(n.id) {
                                log::error!(target: LOG, "dismissing a stale awake notice: {e}");
                            }
                        }
                    }
                    Err(e) => log::error!(target: LOG, "reading notices: {e}"),
                }
                // Read before anything can be answered. Own-code reviews are not among them: `crate::jsbuild`'s proposal
                // recovery resumes those.
                let left = agent.extensions().reviews().unwrap_or_else(|e| {
                    log::error!(target: LOG, "reading the reviews: {e}");
                    Vec::new()
                });
                *self.agent.write().await = Some(agent);
                // Once the agent is in the slot: the resume task looks for it there.
                if let (Some(app), Some(agent)) = (self.arc(), self.agent.read().await.as_ref()) {
                    app.resume_reviews(agent, left);
                }
                // The started agent may have created the store, or a restore replaced it.
                self.reload_home();
                AppStatus::Running
            }
            Err(e) => {
                log::error!(target: LOG, "agent start failed: {e}");
                AppStatus::Failed(e.to_string())
            }
        };
        self.suspended.store(false, Ordering::SeqCst);
        self.set_status(status.clone());
        if reopening {
            // The status did not change; the waker task picks up the new wake state.
            self.kick.send_replace(());
        }
        if let Some((
            approvals,
            notices,
            surfaces,
            extensions,
            skills,
            secrets,
            source,
            runs,
            wake,
        )) = inbox_changes
        {
            self.spawn_inbox(
                approvals, notices, surfaces, extensions, skills, secrets, source, runs, wake,
            );
        }
        self.reapply().await;
        status
    }

    /// While `Failed`, takes the agent left in the slot (by a terminal resume or a timed-out
    /// shutdown) out and closes it. The wait for its calls in flight is bounded by
    /// [`AgentConfig::close_timeout`]; returns `false` if they did not finish (the agent stays,
    /// still `Failed`). The caller holds `boot_lock`.
    pub(crate) async fn clear_failed(&self) -> bool {
        if !matches!(self.status(), AppStatus::Failed(_)) {
            return true;
        }
        let bound = self.cfg.agent.close_timeout;
        let Ok(mut slot) = tokio::time::timeout(bound, self.agent.write()).await else {
            log::error!(target: LOG, "the failed agent's calls did not finish within {bound:?}");
            return false;
        };
        let failed = slot.take();
        drop(slot);
        *self.wake.lock().unwrap() = None;
        self.stop_installs().await;
        if let Some(agent) = failed {
            if let Err(e) = agent.close().await {
                log::error!(target: LOG, "closing the failed agent: {e}");
            }
        }
        true
    }

    /// Resumes the agent in the background, unless paused (also by the awake cap), `Failed`
    /// (its agent is not closed yet), not running or a resume already runs (that one finishes
    /// the work this one would do).
    pub(crate) fn wake(self: &Arc<Self>) {
        let Some(rt) = self.rt.get() else { return };
        if self.paused.load(Ordering::SeqCst)
            || self.awake.lock().unwrap().paused
            || matches!(self.status(), AppStatus::Failed(_))
        {
            // No resume will settle the boot; the plan (off) applies as it is.
            self.unsettled.store(false, Ordering::SeqCst);
            return;
        }
        // Nothing to resume yet (`Starting`: the boot wakes the agent itself once it runs), or
        // nothing to resume at all.
        if self.status() != AppStatus::Running || self.resuming.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        rt.spawn(async move {
            // Ends the flight and settles the boot even if the resume panics.
            let flight = Flight(app.clone());
            app.reopen().await;
            app.resume().await;
            drop(flight);
            app.reapply().await;
        });
    }

    /// Reopens the agent closed while it waited on the user (module doc), if it is: boots it
    /// again, keeping the status `Running`. Returns whether it was suspended. The caller resumes
    /// it ([`App::wake`]).
    pub(crate) async fn reopen(&self) -> bool {
        if !self.suspended.load(Ordering::SeqCst) {
            return false;
        }
        let _boot = self.boot_lock.lock().await;
        if self.suspended.load(Ordering::SeqCst) {
            self.boot_locked().await;
        }
        true
    }

    /// A read guard on the agent's slot, reopening a suspended agent first (module doc), and
    /// whether it did. Taken under `boot_lock`, which a suspend holds throughout, so no suspend
    /// empties the slot between the reopen and the guard; one that starts later cannot take the
    /// slot while the guard is held. The caller resumes a reopened agent ([`App::wake`]).
    pub(crate) async fn slot_reopened(
        &self,
    ) -> (tokio::sync::RwLockReadGuard<'_, Option<Agent>>, bool) {
        let _boot = self.boot_lock.lock().await;
        let reopened = self.suspended.load(Ordering::SeqCst);
        if reopened {
            self.boot_locked().await;
        }
        (self.agent.read().await, reopened)
    }

    /// A read guard on the agent's slot for an App or UI call (final review I1): the slot as it
    /// is, unless the agent is closed for waiting on the user or reopening (`suspended`, the slot
    /// empty). Then it reopens the agent ([`App::slot_reopened`], waiting for a reopen under way)
    /// and resumes it ([`App::wake`]), so the call is served instead of failing with
    /// [`AppError::NotRunning`] while the status says `Running`. The caller must hold neither
    /// `boot_lock` nor `apply_lock` (a reopen takes both), nor a guard on the slot.
    pub(crate) async fn slot(&self) -> tokio::sync::RwLockReadGuard<'_, Option<Agent>> {
        let slot = self.agent.read().await;
        if slot.is_some() || !self.suspended.load(Ordering::SeqCst) {
            return slot;
        }
        drop(slot);
        let (slot, reopened) = self.slot_reopened().await;
        if reopened {
            if let Some(app) = self.me.upgrade() {
                app.wake();
            }
        }
        slot
    }

    /// Whether the agent may be closed for waiting on the user now (module doc): it runs, its
    /// last report waits only on the user with no replay-unsafe call running, no UI is attached,
    /// nothing is paused, and the approvals have not changed since `seen`.
    fn may_suspend(&self, seen: Option<u64>) -> bool {
        let wake = self.wake.lock().unwrap().as_ref().map(|rx| *rx.borrow());
        let approvals = self
            .approvals
            .lock()
            .unwrap()
            .as_ref()
            .map(|rx| *rx.borrow());
        self.status() == AppStatus::Running
            && !self.suspended.load(Ordering::SeqCst)
            && !self.ui_visible.load(Ordering::SeqCst)
            && !self.paused.load(Ordering::SeqCst)
            && !self.awake.lock().unwrap().paused
            && !self.cfg.agent.awake.held()
            && wake.is_some_and(|w| w.waiting_on_user && w.suspendable)
            && approvals.is_some()
            && seen.is_none_or(|seen| approvals == Some(seen))
            && !matches!(
                (*self.suspend_given_up.lock().unwrap(), approvals, wake),
                (Some(given_up), Some(a), Some(w)) if given_up == (a, w)
            )
    }

    /// Closes the agent the clean way ([`Agent::close`]) because it waits only on the user with
    /// no UI attached (module doc), unless that stopped holding. `seen` is the approval change
    /// count the decision was made at. Holds `boot_lock` throughout, so an answer or a boot waits
    /// for it and then reopens ([`App::slot_reopened`]). It takes the slot only when no call is
    /// in flight (`try_write`: it never holds up a call), and checks the decision again then.
    /// While a call is in flight it waits [`SUSPEND_RETRY`] before the next plan decides again;
    /// the plan is kept until then ([`App::reapply`]). A fresh report that fails
    /// [`SUSPEND_REPORT_TRIES`] times in a row, or takes longer than [`SUSPEND_REPORT_TIMEOUT`],
    /// gives the close up ([`App::give_up_suspend`]), so the normal plan applies. Keeps the closed
    /// agent's last report as the wake state, so the plan keeps the alarm of a sleep it named.
    async fn suspend_waiting(self: Arc<Self>, seen: u64) {
        let _done = Suspending(self.clone());
        let outcome = {
            let _boot = self.boot_lock.lock().await;
            self.suspend_locked(seen).await
        };
        if outcome == Suspend::Busy {
            log::info!(target: LOG, "waiting on the user: not closed yet; trying again");
            tokio::time::sleep(SUSPEND_RETRY).await;
        } else if outcome == Suspend::NotNow {
            log::info!(target: LOG, "waiting on the user: not closing now");
        }
    }

    /// [`App::suspend_waiting`] under `boot_lock`.
    async fn suspend_locked(&self, seen: u64) -> Suspend {
        if !self.may_suspend(Some(seen)) {
            return Suspend::NotNow;
        }
        let Ok(mut slot) = self.agent.try_write() else {
            return Suspend::Busy;
        };
        if !self.may_suspend(Some(seen)) {
            return Suspend::NotNow;
        }
        // The runtime's report as it stands now, with no call in flight (module doc "Just
        // answered"); it also updates the wake state the check reads.
        // Bounded (final review M1): a report that does not come gives the close up, and so do
        // [`SUSPEND_REPORT_TRIES`] failed ones in a row; the normal plan then applies.
        let fresh = match slot.as_ref() {
            Some(agent) => {
                tokio::time::timeout(self.cfg.suspend_report_timeout(), self.fresh_report(agent))
                    .await
            }
            None => return Suspend::NotNow,
        };
        match fresh {
            Ok(Ok(w)) => {
                self.report_failures.store(0, Ordering::SeqCst);
                if !(w.waiting_on_user && w.suspendable) {
                    return Suspend::NotNow;
                }
            }
            Ok(Err(e)) => {
                let failures = self.report_failures.fetch_add(1, Ordering::SeqCst) + 1;
                log::warn!(target: LOG, "waiting on the user: no fresh report ({failures}): {e}");
                if failures >= SUSPEND_REPORT_TRIES {
                    self.give_up_suspend(seen);
                    return Suspend::NotNow;
                }
                // Tried again shortly, keeping the plan.
                return Suspend::Busy;
            }
            Err(_) => {
                log::warn!(
                    target: LOG,
                    "waiting on the user: no fresh report within {:?}",
                    self.cfg.suspend_report_timeout()
                );
                self.give_up_suspend(seen);
                return Suspend::NotNow;
            }
        }
        if !self.may_suspend(Some(seen)) {
            return Suspend::NotNow;
        }
        // Marked before the last look at the UI: `set_ui_visible` sets `ui_visible` and then reads
        // `suspended`, so a UI attaching meanwhile is either seen here or reopens the agent.
        self.suspended.store(true, Ordering::SeqCst);
        if self.ui_visible.load(Ordering::SeqCst) {
            self.suspended.store(false, Ordering::SeqCst);
            return Suspend::NotNow;
        }
        let Some(agent) = slot.take() else {
            self.suspended.store(false, Ordering::SeqCst);
            return Suspend::NotNow;
        };
        let last = self.wake.lock().unwrap().as_ref().map(|rx| *rx.borrow());
        let (tx, rx) = watch::channel(WakeState {
            active: false,
            ..last.unwrap_or(WakeState::IDLE)
        });
        drop(tx);
        *self.wake.lock().unwrap() = Some(rx);
        *self.approvals.lock().unwrap() = None;
        drop(slot);
        log::info!(target: LOG, "waiting on the user: closing the agent");
        #[cfg(feature = "test-hooks")]
        if let Some(gate) = &self.cfg.debug_close_gate {
            gate.notified().await;
        }
        #[cfg(feature = "test-hooks")]
        if self.panic_next_close.swap(false, Ordering::SeqCst) {
            panic!("debug: the close for waiting on the user panicked");
        }
        if let Err(e) = agent.close().await {
            log::error!(target: LOG, "closing the agent waiting on the user: {e}");
        }
        #[cfg(feature = "test-hooks")]
        self.suspend_closes.fetch_add(1, Ordering::SeqCst);
        Suspend::Closed
    }

    /// Gives up closing the agent for waiting on the user (final review M1) at approval change
    /// count `seen` and the current wake state: [`App::may_suspend`] holds no more until either
    /// changes (or [`App::set_ui_visible`] attaches a UI, or a boot clears it), so the next plan
    /// pass applies the normal plan instead of trying again.
    fn give_up_suspend(&self, seen: u64) {
        self.report_failures.store(0, Ordering::SeqCst);
        let wake = self.wake.lock().unwrap().as_ref().map(|rx| *rx.borrow());
        if let Some(wake) = wake {
            log::warn!(target: LOG, "waiting on the user: close given up; the plan applies");
            *self.suspend_given_up.lock().unwrap() = Some((seen, wake));
        }
    }

    /// [`Agent::wake_report`] for [`App::suspend_locked`], with its test hooks.
    async fn fresh_report(&self, agent: &Agent) -> Result<WakeState, AgentError> {
        #[cfg(feature = "test-hooks")]
        {
            if self.hang_next_wake_report.swap(false, Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            let failed = self
                .fail_next_wake_reports
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
            if failed {
                return Err(AgentError::BadResult("debug: wakeReport failed".into()));
            }
        }
        agent.wake_report().await
    }

    /// [`Agent::resume`], again up to [`RESUME_RETRIES`] times in a row while the runtime was
    /// restarted under it. Any other failure is logged and reported, never retried;
    /// [`AgentError::Terminal`] also makes the status `Failed` (so the plan turns `OFF`).
    ///
    /// A resume that fails (say with `BadResult`) leaves the last wake in place: if that was
    /// active, the heartbeat alarm resumes again every [`AppConfig::heartbeat_ms`]. After
    /// [`MAX_FAILED_RESUMES`] failures in a row the plan backs off (module doc); a success
    /// resets the count.
    async fn resume(&self) {
        let slot = self.agent.read().await;
        let Some(agent) = slot.as_ref() else { return };
        for attempt in 0..=RESUME_RETRIES {
            self.resume_calls.fetch_add(1, Ordering::SeqCst);
            #[cfg(feature = "test-hooks")]
            if self.panic_next_resume.swap(false, Ordering::SeqCst) {
                panic!("debug: resume panicked");
            }
            #[cfg(feature = "test-hooks")]
            let failed = self
                .fail_next_resumes
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
            #[cfg(not(feature = "test-hooks"))]
            let failed = false;
            let result = if failed {
                Err(AgentError::BadResult("debug: resume failed".into()))
            } else {
                agent.resume().await
            };
            match result {
                Ok(_) => {
                    *self.failed_resumes.lock().unwrap() = (0, None);
                    return;
                }
                Err(AgentError::RuntimeRestarted) if attempt < RESUME_RETRIES => {
                    log::warn!(target: LOG, "resume: runtime restarted; resuming again");
                }
                Err(AgentError::Terminal(reason)) => {
                    log::error!(target: LOG, "resume: storage is unrecoverable: {reason}");
                    self.set_status(AppStatus::Failed(reason));
                    return;
                }
                Err(e) => {
                    log::error!(target: LOG, "resume failed: {e}");
                    if !matches!(e, AgentError::RuntimeRestarted) {
                        self.count_failed_resume();
                    }
                    let report = json!({"error": e.to_string()});
                    if let Err(e) = agent.report("resume_failed", &report) {
                        log::error!(target: LOG, "reporting a failed resume: {e}");
                    }
                    return;
                }
            }
        }
    }

    /// Counts a failed resume (module doc): only while the last wake keeps the process awake
    /// (a failure with nothing to run renews nothing). Once the count has reached
    /// [`MAX_FAILED_RESUMES`], every failure, counted or not, moves the retry alarm an hour
    /// past it, so a retry that fails never leaves an alarm in the past.
    fn count_failed_resume(&self) {
        let now = self.cfg.agent.clock.now_ms();
        let wake = self.wake.lock().unwrap().as_ref().map(|rx| *rx.borrow());
        let awake = wake.is_some_and(|w| {
            plan_with(w, now, false, self.cfg.heartbeat_ms)
                .wakelock_ms
                .is_some()
        });
        let mut failed = self.failed_resumes.lock().unwrap();
        if awake {
            failed.0 = failed.0.saturating_add(1);
        }
        if failed.0 >= MAX_FAILED_RESUMES {
            // Wall clock: the platform's alarm takes an epoch time.
            failed.1 = Some(now.saturating_add(FAILED_RESUME_RETRY_MS));
        }
    }

    /// Computes the plan from the current state, applies it and, when the wakelock turns on
    /// or off, writes a `wakelock` report (only logs it without an agent). Until the boot
    /// settles (module doc) only a plan that runs the service is applied; otherwise nothing
    /// is, and the last plan applied is returned.
    async fn reapply(&self) -> WakePlan {
        let _apply = self.apply_lock.lock().await;
        let wake = self.wake.lock().unwrap().as_ref().map(|rx| *rx.borrow());
        let now = self.cfg.agent.clock.now_ms();
        let held = self.cfg.agent.awake.held()
            && matches!(self.status(), AppStatus::Running | AppStatus::Starting);
        // Core work with no agent to report it (a boot) holds too.
        let wake = wake.or_else(|| held.then_some(WakeState::IDLE));
        let next = match wake {
            Some(wake) if held || self.status() == AppStatus::Running => {
                let wake = match self.failed_resumes.lock().unwrap().1 {
                    Some(retry_at) => WakeState {
                        active: false,
                        at_ms: Some(retry_at),
                        alarm_at_ms: wake.alarm_at_ms,
                        ..WakeState::IDLE
                    },
                    None => wake,
                };
                let wake = match held {
                    true => WakeState {
                        active: true,
                        ..wake
                    },
                    false => wake,
                };
                let paused = self.paused.load(Ordering::SeqCst);
                let next = plan_with(wake, now, paused, self.cfg.heartbeat_ms);
                if self.awake_cap(next.wakelock_ms.is_some()).await {
                    // Only the cap's pause keeps the must-fire alarm; a user Stop cancels it.
                    if paused {
                        WakePlan::OFF
                    } else {
                        capped(wake.alarm_at_ms)
                    }
                } else {
                    next
                }
            }
            _ => WakePlan::OFF,
        };
        // Waiting only on the user with no UI (module doc): close the agent first, keeping the
        // last plan (the service and the wakelock) until the close has finished; the pass after
        // it applies the plan.
        if self.may_suspend(None) {
            let seen = self
                .approvals
                .lock()
                .unwrap()
                .as_ref()
                .map(|rx| *rx.borrow());
            if let (Some(seen), Some(app), Some(rt)) = (seen, self.me.upgrade(), self.rt.get()) {
                if !self.suspending.swap(true, Ordering::SeqCst) {
                    rt.spawn(app.suspend_waiting(seen));
                }
            }
        }
        // Kept for every pass while a close is under way or due again, whatever `may_suspend`
        // says by now (`suspended` is set before the close starts): `suspend_waiting` clears the
        // flag only after the close has returned, then kicks the next pass. With no plan
        // applied yet, none is applied.
        if self.suspending.load(Ordering::SeqCst) {
            return self.last_plan().unwrap_or(WakePlan::OFF);
        }
        if self.unsettled.load(Ordering::SeqCst) && !next.service {
            self.cfg
                .platform
                .backstop(now.saturating_add(self.cfg.heartbeat_ms));
            return self.last_plan().unwrap_or(WakePlan::OFF);
        }
        self.cfg.platform.apply(&next);
        let prev = self.last_plan.lock().unwrap().replace(next);
        let held = next.wakelock_ms.is_some();
        if prev.is_some_and(|p| p.wakelock_ms.is_some()) != held {
            log::info!(target: LOG, "wakelock held={held}");
            if let Some(agent) = self.agent.read().await.as_ref() {
                let report = json!({"held": held, "capMs": WAKELOCK_CAP_MS});
                if let Err(e) = agent.report("wakelock", &report) {
                    log::error!(target: LOG, "wakelock report: {e}");
                }
            }
        }
        next
    }

    /// The awake cap (module doc); `held` is whether the plan before the cap keeps the
    /// process awake (the wakelock: active work, or a sleep due within the grace window, so a
    /// short poll loop counts as awake throughout). Returns whether the work is paused by it.
    /// Starts the window when the plan holds the wakelock with no UI attached, ends it
    /// otherwise, and pauses once the window reaches [`AWAKE_CAP_MS`] on the monotonic clock.
    /// The caller holds `apply_lock`.
    async fn awake_cap(&self, held: bool) -> bool {
        let now = self.cfg.agent.clock.monotonic_ms();
        {
            let mut cap = self.awake.lock().unwrap();
            if cap.paused {
                return true;
            }
            if !held || self.ui_visible.load(Ordering::SeqCst) {
                cap.since_ms = None;
                return false;
            }
            let since = *cap.since_ms.get_or_insert(now);
            if now.saturating_sub(since) < AWAKE_CAP_MS {
                return false;
            }
        }
        self.enter_awake_pause().await;
        true
    }

    /// Pauses the work for the awake cap: the runtime's scheduling
    /// ([`Agent::set_scheduling_paused`]), the notification and the `AwakePaused` notice. The
    /// caller holds `apply_lock`.
    async fn enter_awake_pause(&self) {
        {
            let mut cap = self.awake.lock().unwrap();
            cap.since_ms = None;
            cap.paused = true;
        }
        log::warn!(target: LOG, "awake cap: background work paused after {AWAKE_CAP_MS} ms");
        self.cfg.platform.awake_paused(true);
        let notice = match self.agent.read().await.as_ref() {
            Some(agent) => {
                // Kept in the agent even when the call fails: a restarted runtime boots paused.
                if let Err(e) = agent.set_scheduling_paused(true).await {
                    log::error!(target: LOG, "pausing the runtime's scheduling: {e}");
                }
                agent
                    .add_notice(NoticeKind::AwakePaused, json!({"capMs": AWAKE_CAP_MS}))
                    .map_err(|e| log::error!(target: LOG, "awake notice: {e}"))
                    .ok()
            }
            None => None,
        };
        self.awake.lock().unwrap().notice = notice;
    }

    /// The waker task: applies a plan on every status change, every change of the agent's
    /// wake state and every tick while the service runs. Ends when the app is dropped.
    fn spawn_waker(self: &Arc<Self>) {
        let app: Weak<Self> = Arc::downgrade(self);
        let mut kick = self.kick.subscribe();
        let mut holds = self.cfg.agent.awake.subscribe();
        tokio::spawn(async move {
            loop {
                let Some(a) = app.upgrade() else { return };
                holds.borrow_and_update();
                kick.borrow_and_update();
                let mut wake = a.wake.lock().unwrap().clone();
                if let Some(rx) = wake.as_mut() {
                    rx.borrow_and_update();
                }
                let plan = a.reapply().await;
                let tick = a.cfg.tick;
                drop(a);
                tokio::select! {
                    changed = kick.changed() => if changed.is_err() { return },
                    changed = holds.changed() => if changed.is_err() { return },
                    () = wake_changed(&mut wake) => {}
                    () = tokio::time::sleep(tick), if plan.service => {}
                }
            }
        });
    }
}

/// `/fs/shared/<name>`, if `name` can be one VFS path segment.
fn tree_prefix(name: &str) -> Result<ResourcePath, AppError> {
    if crate::vfs::valid_tree_name(name) {
        path::fs(&format!("/shared/{name}")).map_err(|_| AppError::BadTreeName(name.to_owned()))
    } else {
        Err(AppError::BadTreeName(name.to_owned()))
    }
}

/// A resume in flight: dropping it (at the end, or while unwinding from a panic) ends the
/// flight and settles the boot. After a panic it kicks the waker task, which applies the plan
/// the panicked task no longer will.
struct Flight(Arc<App>);

impl Drop for Flight {
    fn drop(&mut self) {
        self.0.resuming.store(false, Ordering::SeqCst);
        self.0.unsettled.store(false, Ordering::SeqCst);
        if std::thread::panicking() {
            self.0.kick.send_replace(());
        }
    }
}

/// A close for waiting on the user under way ([`App::suspend_waiting`]): dropping it (at the
/// end, or while unwinding from a panic or a cancelled task) clears `suspending` and kicks the
/// waker task, whose pass then applies the plan [`App::reapply`] kept meanwhile. Without it a
/// panic would leave every later pass keeping that plan, `shutdown`'s too.
struct Suspending(Arc<App>);

impl Drop for Suspending {
    fn drop(&mut self) {
        self.0.suspending.store(false, Ordering::SeqCst);
        self.0.kick.send_replace(());
    }
}

/// How [`App::suspend_locked`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Suspend {
    /// The agent was closed.
    Closed,
    /// A call was in flight, or the runtime's report failed (fewer than
    /// [`SUSPEND_REPORT_TRIES`] times in a row); tried again shortly.
    Busy,
    /// The decision no longer holds.
    NotNow,
}

/// Resolves when `rx` sees a new value; never without one (or once its agent is gone).
async fn wake_changed(rx: &mut Option<watch::Receiver<WakeState>>) {
    if let Some(rx) = rx {
        if rx.changed().await.is_ok() {
            return;
        }
    }
    std::future::pending().await
}

/// Settings → MCP servers (plan 2e decisions 1, 10–12). The store is `config/mcp.json`
/// ([`McpStore`]); each token is the secret [`mcp::secret_name`], bound to the server's origin
/// and header ([`mcp::binding`]). With the agent running its own secret store and grants are
/// changed (egress uses a new token from its next hop); otherwise the data directory's, opened
/// under `boot_lock` so no boot takes it meanwhile.
impl App {
    /// The configured MCP servers for Settings, also published to [`App::watch_mcp_servers`].
    /// Tokens are never in it, only whether one is stored.
    pub async fn mcp_servers(&self) -> Result<Vec<UiMcpServer>, AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        self.publish_mcp(&McpStore::open(&self.config_dir())?, &keys)
    }

    /// The MCP servers ([`App::mcp_servers`]), then each change made through this app.
    pub fn watch_mcp_servers(&self) -> watch::Receiver<Arc<Vec<UiMcpServer>>> {
        self.mcp_servers.subscribe()
    }

    /// Adds or edits an MCP server (trusted UI only; no host function reaches this). In
    /// order: the input is checked ([`McpStore::prepare`]); on a URL change (or for a newly
    /// added name) the server's `mcp:<name>/*` grants are revoked and its read-only set
    /// forgotten, so nothing is inherited (decision 12), and a token that goes is removed; only
    /// then is the store written, so a save that fails part way never leaves the new URL with
    /// the old URL's grants or token (final review T2); a new token is stored; a running agent
    /// is told, and connects again to a server given a new token (final review M4). A token
    /// the input carries is held zeroized and never leaves Rust. A server turned off has its
    /// open `McpUnreachable` notices dismissed.
    ///
    /// `auth_kind` is the sheet's Authentication: `none`, `token` (in `auth_header`) or `oauth`
    /// (sign in, with the optional pre-registered `client_id`). A new token is taken only with
    /// `token`. A token is removed when `clear_token` is set, or, unless the input carries a new
    /// one, when the URL or the token header changes: it was bound to the old ones, and the
    /// server then shows `token-needed`.
    ///
    /// An auth change ([`mcp::SaveEffect::auth_changed`]: another kind, or another client id) is
    /// fresh as a URL change is (plan P11): the grants, read-only opt-in and pins go, and so does
    /// the credential under `mcp-<server>`, a sign-in's included. Choosing `none` deletes it too
    /// ([`mcp::SaveEffect::removed_auth`]). A description, on/off or "On my local network" edit
    /// keeps a sign-in. A fresh save also dismisses the server's open `McpSignInNeeded` notice:
    /// its sign-in state went with the old URL or auth (final review I1).
    pub async fn save_mcp_server(&self, input: UiMcpServerInput) -> Result<(), AppError> {
        let UiMcpServerInput {
            original_name,
            name,
            url,
            description,
            on,
            local_network,
            auth_kind,
            auth_header,
            client_id,
            token,
            clear_token,
        } = input;
        let token = token.map(Zeroizing::new);
        if let Some(t) = &token {
            if clear_token {
                return Err(McpError::Invalid(
                    "Enter a new token or remove the saved one, not both".into(),
                )
                .into());
            }
            mcp::check_token(t)?;
        }
        // The sheet offers these three; an Anytype server is saved by `save_anytype_server`.
        let auth = match auth_kind.as_str() {
            "none" => None,
            "token" => Some(McpAuth::for_header(auth_header.as_deref())),
            "oauth" => Some(McpAuth::OAuth {
                client_id: client_id
                    .map(|c| c.trim().to_owned())
                    .filter(|c| !c.is_empty()),
            }),
            _ => {
                return Err(McpError::Invalid("Choose None, Token or Sign in".into()).into());
            }
        };
        if token.is_some() && !matches!(auth, Some(McpAuth::Token { .. })) {
            return Err(McpError::Invalid(
                "A token is saved only with Token authentication".into(),
            )
            .into());
        }
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        // Held from the read to the write of `mcp.json` (fix round 1, M1), never across an await.
        let store_lock = self.mcp_state.lock_store();
        let mut store = McpStore::open(&self.config_dir())?;
        let old = original_name.as_deref().and_then(|o| store.get(o)).cloned();
        if old
            .as_ref()
            .is_some_and(|o| matches!(o.auth, Some(McpAuth::Anytype { .. })))
        {
            return Err(
                McpError::Invalid("An Anytype server has no address to edit".into()).into(),
            );
        }
        let old_auth = old.as_ref().and_then(|o| o.auth.as_ref());
        // Read-only auto-allow is set on the server page ([`App::set_mcp_read_only_auto`]); an
        // edit keeps it, unless the URL or the auth changes (a new server: it asks, decision
        // 12, P11). Decided here, as `SaveEffect` will, so the pins never reach the store.
        let kept = old.as_ref().filter(|o| {
            mcp::config::normalized_url(&url).is_some_and(|u| Some(u.as_str()) == o.url.as_deref())
                && !mcp::config::auth_changes(o.auth.as_ref(), auth.as_ref())
        });
        let server = McpServer {
            name: name.clone(),
            url: Some(url),
            description,
            on,
            local_network,
            read_only_auto: kept.is_some_and(|o| o.read_only_auto),
            pins: kept.and_then(|o| o.pins.clone()),
            auth,
        };
        // An MCP server shares no origin with a model provider.
        let providers = crate::providers::custom::CustomStore::open(&self.config_dir())?;
        let taken = crate::providers::registry::Registry::new(
            providers.providers().to_vec(),
            keys.ext_providers(),
            vec![],
        )
        .provider_origins();
        let prepared = store.prepare(server, original_name.as_deref(), &taken)?;
        let effect = prepared.effect;
        let saved = prepared.server.clone();
        let secret = mcp::secret_name(&saved.name);
        // A token's header edit: the token was bound to the old header.
        let header_changed = matches!(
            (old_auth, saved.auth.as_ref()),
            (Some(a @ McpAuth::Token { .. }), Some(b @ McpAuth::Token { .. })) if a != b
        );
        // A stored token or sign-in not bound as the server was (a restore onto this data
        // directory with another URL, a secret set by hand) is not this server's: it goes, with
        // the grants, as for a URL change.
        let stale = old.as_ref().is_some_and(|o| {
            keys.stored_binding(&secret)
                .is_some_and(|b| Some(&b) != mcp::binding(o).as_ref())
        });
        let fresh = old.is_none() || effect.url_changed || effect.auth_changed || stale;
        // Before the store names the new URL (final review T2). An answer observed after
        // `forget` and before the endpoints change is from the old URL under the new
        // generation; `replace_endpoints` drops it with the URL change (final review M2).
        if fresh {
            keys.revoke_grants(&saved.name)?;
            self.mcp_state.forget(&saved.name);
            // The need went with the state (another URL, kind or client: final review I1). No
            // challenge of the new generation is read before `apply_servers` below.
            self.mcp_state
                .dismiss_sign_in_notices(keys.policy(), &saved.name)
                .map_err(AgentError::from)?;
        }
        if token.is_none() && (fresh || effect.removed_auth || header_changed || clear_token) {
            keys.remove_token(&secret)?;
        }
        store.commit_prepared(prepared)?;
        drop(store_lock);
        if let (Some(t), Some(b)) = (&token, mcp::binding(&saved)) {
            keys.set_token(b, t, saved.local_network)?;
        }
        self.apply_servers(&store.servers());
        self.mcp_changed(slot.as_ref()).await;
        if let Some(agent) = slot.as_ref().filter(|_| token.is_some() && saved.on) {
            // The entry the runtime reads is unchanged by a new token (the header holds its
            // placeholder), so a server that failed on the old one is connected again.
            agent.mcp_reconnect(&saved.name).await;
        }
        if !saved.on {
            keys.dismiss_unreachable(&saved.name)?;
        }
        self.publish_mcp(&store, &keys)?;
        Ok(())
    }

    /// Adds (`original_name` unset) or edits the Anytype server (trusted UI only). It has no
    /// URL or token: its address and key come from the Anytype link at runtime. An add, or an
    /// edit that changes the `package` or `tier` (another install, another tool set), is
    /// *fresh* as a URL change is: its `mcp:<name>/*` grants are revoked and its read-only set
    /// and pins forgotten, before the store is written. A description or on/off edit keeps
    /// them all. `Only one Anytype server can be added` and the package rule are
    /// [`McpStore::prepare`]'s.
    pub async fn save_anytype_server(&self, input: UiAnytypeServerInput) -> Result<(), AppError> {
        let UiAnytypeServerInput {
            original_name,
            name,
            description,
            on,
            package,
            tier,
        } = input;
        let tier = mcp::AnytypeTier::parse(&tier)
            .ok_or_else(|| McpError::Invalid("Choose small, large or full".into()))?;
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let store_lock = self.mcp_state.lock_store();
        let mut store = McpStore::open(&self.config_dir())?;
        let old = original_name.as_deref().and_then(|o| store.get(o)).cloned();
        if old
            .as_ref()
            .is_some_and(|o| !matches!(o.auth, Some(McpAuth::Anytype { .. })))
        {
            return Err(McpError::Invalid("This is not the Anytype server".into()).into());
        }
        // Fresh: a new server, or another package or tier (the same test as
        // `SaveEffect::auth_changed`, made first so the pins never reach the store).
        let auth = McpAuth::Anytype { package, tier };
        let fresh = old.as_ref().is_none_or(|o| o.auth.as_ref() != Some(&auth));
        let kept = old.as_ref().filter(|_| !fresh);
        let server = McpServer {
            name,
            url: None,
            description,
            on,
            local_network: false,
            read_only_auto: kept.is_some_and(|o| o.read_only_auto),
            pins: kept.and_then(|o| o.pins.clone()),
            auth: Some(auth),
        };
        let prepared = store.prepare(server, original_name.as_deref(), &[])?;
        let saved = prepared.server.clone();
        debug_assert_eq!(
            fresh,
            old.is_none() || prepared.effect.auth_changed,
            "fresh and auth_changed agree"
        );
        if fresh {
            keys.revoke_grants(&saved.name)?;
            self.mcp_state.forget(&saved.name);
        }
        store.commit_prepared(prepared)?;
        drop(store_lock);
        // Turned off: unbound and cleared. Another tier or package: the old endpoint goes and,
        // while an agent runs, the new one connects (preflight F5).
        self.apply_servers(&store.servers());
        self.mcp_changed(slot.as_ref()).await;
        if !saved.on {
            keys.dismiss_unreachable(&saved.name)?;
        }
        self.publish_mcp(&store, &keys)?;
        Ok(())
    }

    /// Deletes MCP server `name` (trusted UI only): the store first, then its token, its
    /// `mcp:<name>/*` grants, its read-only set and its open `McpUnreachable` and
    /// `McpSignInNeeded` notices (decision 12, final review I1); a running agent is told.
    pub async fn remove_mcp_server(&self, name: &str) -> Result<(), AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let store_lock = self.mcp_state.lock_store();
        let mut store = McpStore::open(&self.config_dir())?;
        let gone = store.remove(name)?;
        drop(store_lock);
        keys.remove_token(&mcp::secret_name(&gone.name))?;
        // The Anytype server removed: unbound, its key and endpoint dropped.
        self.apply_servers(&store.servers());
        keys.revoke_grants(&gone.name)?;
        self.mcp_state.forget(&gone.name);
        self.mcp_changed(slot.as_ref()).await;
        keys.dismiss_unreachable(&gone.name)?;
        self.mcp_state
            .dismiss_sign_in_notices(keys.policy(), &gone.name)
            .map_err(AgentError::from)?;
        self.publish_mcp(&store, &keys)?;
        Ok(())
    }

    /// The server page's "Allow read-only tools without asking" on server `name` (trusted UI
    /// only; no host function reaches this): `true` pins the digests of the tools and
    /// instructions observed now, refused with `Connect the server first.` before they were;
    /// `false` clears them ([`McpState::set_read_only_auto`]). A running agent is told, so the
    /// runtime's replay hint follows. `shown` is [`UiMcpServer::shown`] as the page displayed
    /// it: turning on is refused with `The server's tools changed; look again.` when what Rust
    /// has observed since differs (final review m1).
    pub async fn set_mcp_read_only_auto(
        &self,
        name: &str,
        on: bool,
        shown: Option<&str>,
    ) -> Result<(), AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        self.mcp_state
            .set_read_only_auto(&self.config_dir(), name, on, shown)?;
        let store = McpStore::open(&self.config_dir())?;
        self.configure_anytype_from(&store.servers());
        self.mcp_changed(slot.as_ref()).await;
        self.publish_mcp(&store, &keys)?;
        Ok(())
    }

    /// Settings' **Reconnect** on server `name`: a running agent connects to it again. A
    /// server that is not configured is [`McpError::Invalid`].
    pub async fn reconnect_mcp_server(&self, name: &str) -> Result<(), AppError> {
        let store = McpStore::open(&self.config_dir())?;
        let Some(s) = store.get(name) else {
            let shown = mcp::config::shown(name);
            return Err(McpError::Invalid(format!("No server is named {shown}")).into());
        };
        if matches!(s.auth, Some(McpAuth::Anytype { .. })) {
            // The link connects (binding even with no agent running, Decision 13); its state
            // reaches Settings through `watch_mcp_servers`.
            self.configure_anytype_from(&store.servers());
            self.cfg.agent.anytype.connect_now().await;
            return Ok(());
        }
        if let Some(agent) = self.agent.read().await.as_ref() {
            agent.mcp_reconnect(name).await;
        }
        Ok(())
    }

    /// The Anytype bridge apps installed, by package (trusted UI: the add sheet's picker).
    pub async fn anytype_find(&self) -> UiAnytypeFind {
        let found = self.cfg.agent.anytype.find().await;
        UiAnytypeFind {
            trusted: found.trusted.into_iter().map(|(p, _)| p).collect(),
            untrusted: found.untrusted,
        }
    }

    /// Anytype's approval screen returned (trusted UI) with `ok` (`RESULT_OK`). Rust never
    /// trusts it: it connects either way and the bridge's answer decides the state. With no
    /// agent running the binding is closed once the answer is in (Decision 13). A server that
    /// is not the Anytype server is [`McpError::Invalid`].
    pub async fn anytype_approval_done(&self, server: &str, ok: bool) -> Result<(), AppError> {
        let store = McpStore::open(&self.config_dir())?;
        if !store
            .get(server)
            .is_some_and(|s| matches!(s.auth, Some(McpAuth::Anytype { .. })))
        {
            let shown = mcp::config::shown(server);
            return Err(McpError::Invalid(format!("No Anytype server is named {shown}")).into());
        }
        log::info!(target: LOG, "Anytype approval returned (ok={ok}); connecting to check");
        self.configure_anytype_from(&store.servers());
        self.cfg.agent.anytype.connect_now().await;
        Ok(())
    }

    /// The Anytype link takes the store's Anytype server (a no-op when unchanged).
    fn configure_anytype_from(&self, servers: &[McpServer]) {
        self.cfg
            .agent
            .anytype
            .configure(AnytypeServer::of_store(servers));
    }

    /// [`Self::configure_anytype_from`] with the store as it is; an unreadable store is logged
    /// (Settings shows that error itself).
    fn configure_anytype(&self) {
        match McpStore::open(&self.config_dir()) {
            Ok(store) => self.configure_anytype_from(&store.servers()),
            Err(e) => log::warn!(target: LOG, "mcp.json for the Anytype link: {e}"),
        }
    }

    /// A save changed `servers`: the Anytype link takes its server (which drops, moves or
    /// connects its endpoint), then the endpoints follow the store.
    pub(crate) fn apply_servers(&self, servers: &[McpServer]) {
        self.configure_anytype_from(servers);
        self.mcp_state.replace_servers(servers);
    }

    /// Tells a running agent that the configured servers changed, so its runtime connects,
    /// disconnects and re-registers tools ([`Agent::mcp_changed`]).
    pub(crate) async fn mcp_changed(&self, agent: Option<&Agent>) {
        if let Some(agent) = agent {
            agent.mcp_changed().await;
        }
    }

    /// Spawns the task that follows [`McpState::changes`] (a runtime's status report, an agent
    /// starting or stopping, a configuration change) into [`App::watch_mcp_servers`]: the
    /// servers last published, each with its state, error, tools and skipped count read again.
    /// It ends when the app is dropped.
    fn spawn_mcp_states(&self) {
        let app: Weak<Self> = self.me.clone();
        let mut changes = self.mcp_state.changes();
        let mut link = self.cfg.agent.anytype.changes();
        tokio::spawn(async move {
            loop {
                let more = tokio::select! {
                    c = changes.changed() => c.is_ok(),
                    c = link.changed() => c.is_ok(),
                };
                if !more {
                    return;
                }
                let Some(a) = app.upgrade() else { return };
                let stored = a
                    .mcp_stored_needs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let list: Vec<UiMcpServer> = a
                    .mcp_servers
                    .borrow()
                    .iter()
                    .map(|u| {
                        let mut u = u.clone();
                        let view = McpView::of(&a.mcp_state, &u.name, u.on);
                        let need = stored.get(&u.name).cloned().flatten();
                        view.apply(&mut u, need);
                        anytype_view(&a.cfg.agent.anytype, &mut u);
                        u
                    })
                    .collect();
                a.mcp_servers.send_if_modified(|cur| {
                    let differs = **cur != list;
                    if differs {
                        *cur = Arc::new(list);
                    }
                    differs
                });
            }
        });
    }

    pub(crate) fn data_dir(&self) -> std::path::PathBuf {
        self.cfg.agent.data_dir.clone()
    }

    pub(crate) fn config_dir(&self) -> std::path::PathBuf {
        self.cfg.agent.data_dir.join(crate::datadir::CONFIG)
    }

    /// The servers in `store` as Settings shows them, published to
    /// [`App::watch_mcp_servers`] and returned.
    pub(crate) fn publish_mcp(
        &self,
        store: &McpStore,
        keys: &McpKeys<'_>,
    ) -> Result<Vec<UiMcpServer>, AppError> {
        let stored: std::collections::HashMap<String, (SecretBinding, CredentialState)> = keys
            .list()?
            .into_iter()
            .map(|(b, st)| (b.name.clone(), (b, st)))
            .collect();
        let mut needs = std::collections::HashMap::new();
        let list: Vec<UiMcpServer> = store
            .servers()
            .iter()
            .map(|s| {
                let secret = mcp::secret_name(&s.name);
                // Stored and bound to this server's origin and header, as `binding` gives it.
                let entry = stored
                    .get(&secret)
                    .filter(|(b, _)| Some(b) == mcp::binding(s).as_ref());
                let credential = match (&s.auth, entry) {
                    (Some(McpAuth::Token { .. }), Some((_, st)))
                        if st.kind == CredentialKind::ApiKey =>
                    {
                        Some(StoredAuth::Token)
                    }
                    // A sign-in's host is read from its credential's non-secret `meta`.
                    (Some(McpAuth::OAuth { .. }), Some((_, st)))
                        if st.kind == CredentialKind::Oauth =>
                    {
                        Some(StoredAuth::SignIn {
                            usable: !st.expired,
                            host: keys.mcp_meta(&secret).map(|m| m.shown_host),
                        })
                    }
                    _ => None,
                };
                let (mut u, need) = ui_mcp_server(s, credential, &self.mcp_state);
                needs.insert(s.name.clone(), need);
                anytype_view(&self.cfg.agent.anytype, &mut u);
                u
            })
            .collect();
        *self
            .mcp_stored_needs
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = needs;
        self.mcp_servers.send_replace(Arc::new(list.clone()));
        Ok(list)
    }
}

/// What Rust knows of a configured server's connection, for Settings: its tools and
/// instructions as egress observed them, which run without asking, and the running runtime's
/// last status.
struct McpView {
    status: Option<mcp::ServerStatus>,
    running: bool,
    tools: Vec<UiMcpTool>,
    read_only_tools: Vec<String>,
    instructions: Option<(String, u32)>,
    shown: Option<String>,
    on: bool,
    /// The live Anytype endpoint holds this server's origin ([`McpState::in_use_by_anytype`]).
    collision: bool,
    /// The server's sign-in state, as egress or a sign-in set it ([`McpState::auth_state`]).
    auth: Option<mcp::McpAuthState>,
}

impl McpView {
    fn of(state: &McpState, name: &str, on: bool) -> Self {
        // Tools, instructions and their digest from one read, so the digest is of what shows.
        let (observed, handshake, shown) = state.shown(name);
        let auto: std::collections::HashSet<String> =
            state.auto_allowed(name).into_iter().collect();
        Self {
            status: state.status(name),
            running: state.running(),
            read_only_tools: observed
                .iter()
                .filter(|t| t.read_only)
                .map(|t| t.name.clone())
                .collect(),
            tools: observed
                .into_iter()
                .map(|t| UiMcpTool {
                    auto_allowed: auto.contains(&t.name),
                    name: t.name,
                    title: t.title.unwrap_or_default(),
                    title_more: t.title_more,
                    description: t.description.unwrap_or_default(),
                    description_more: t.description_more,
                })
                .collect(),
            instructions: handshake.and_then(|h| Some((h.instructions?, h.instructions_more))),
            shown,
            on,
            collision: state.in_use_by_anytype(name),
            auth: state.auth_state(name),
        }
    }

    /// Sets `u`'s state, error, tools, instructions and skipped count: `off`; `token-needed`
    /// (it takes a token and none is stored); `sign-in-needed` (it signs in and has no usable
    /// sign-in: [`UiMcpServer::sign_in_need`] says which, P6); `stopped` (no agent runs); else
    /// the runtime's last status (`connecting`, `connected` or `failed`), `connecting` before
    /// its first. A server on the live Anytype origin is `failed` with
    /// [`mcp::ANYTYPE_COLLISION`].
    ///
    /// `stored_need` is the sign-in need its stored credential gives ([`ui_mcp_server`]); a
    /// `NeedsSignIn` state Rust set (a 401, a refused renewal) takes its place.
    fn apply(self, u: &mut UiMcpServer, stored_need: Option<String>) {
        u.sign_in_need = match self.auth {
            Some(mcp::McpAuthState::NeedsSignIn(need)) => Some(need.as_str().to_owned()),
            _ => stored_need,
        };
        let (state, error, skipped) = if !self.on {
            ("off", None, 0)
        } else if self.collision {
            ("failed", Some(mcp::ANYTYPE_COLLISION.to_owned()), 0)
        } else if u.auth_kind == "token" && !u.has_token {
            ("token-needed", None, 0)
        } else if u.sign_in_need.is_some() {
            ("sign-in-needed", None, 0)
        } else if !self.running {
            ("stopped", None, 0)
        } else {
            match self.status {
                Some(s) => (s.state, s.error, s.skipped),
                None => ("connecting", None, 0),
            }
        };
        u.state = state.into();
        u.error = error;
        u.skipped = skipped;
        u.tools = self.tools;
        u.read_only_tools = self.read_only_tools;
        u.instructions_more = self.instructions.as_ref().map_or(0, |i| i.1);
        u.instructions = self.instructions.map(|i| i.0);
        u.shown = self.shown;
    }
}

/// Sets an Anytype server's state, line and (while `Ready`) endpoint URL from its link. A
/// server the link does not hold yet is `idle`.
fn anytype_view(link: &crate::anytype::AnytypeLink, u: &mut UiMcpServer) {
    if u.kind != "anytype" {
        return;
    }
    let st = link.state(&u.name).unwrap_or(AnytypeState::Idle);
    u.url = match (&st, link.installed()) {
        (AnytypeState::Ready { .. }, Some((addr, tier))) => mcp::anytype_url(addr, tier),
        _ => String::new(),
    };
    u.anytype_state = Some(st.name().to_owned());
    u.anytype_line = Some(st.line());
}

/// What a server's secret `mcp-<server>` holds, bound as the server is.
enum StoredAuth {
    /// A token, for a `token` server.
    Token,
    /// A sign-in, for an `oauth` server: `usable` when it has an access token; `host` from its
    /// `meta`, the sign-in page's host the user confirmed (final review M3).
    SignIn { usable: bool, host: Option<String> },
}

/// Server `s` for Settings ([`McpView::apply`]), with what its secret holds, and the sign-in
/// need that gives.
fn ui_mcp_server(
    s: &McpServer,
    stored: Option<StoredAuth>,
    state: &McpState,
) -> (UiMcpServer, Option<String>) {
    let anytype = match &s.auth {
        Some(McpAuth::Anytype { package, tier }) => Some((package.as_str(), *tier)),
        _ => None,
    };
    let auth_kind = match &s.auth {
        None => "none",
        Some(McpAuth::Token { .. }) => "token",
        Some(McpAuth::OAuth { .. }) => "oauth",
        Some(McpAuth::Anytype { .. }) => "anytype",
    };
    let client_id = match &s.auth {
        Some(McpAuth::OAuth { client_id }) => client_id.clone(),
        _ => None,
    };
    let (has_token, auth_host, sign_in_need) = match (&s.auth, stored) {
        (Some(McpAuth::Token { .. }), Some(StoredAuth::Token)) => (true, None, None),
        (Some(McpAuth::OAuth { .. }), Some(StoredAuth::SignIn { usable, host })) => {
            // The expired shape: signed in once, the renewal was refused.
            let need = (!usable).then(|| "sign-in-again".to_owned());
            (usable, host, need)
        }
        (Some(McpAuth::OAuth { .. }), _) => (false, None, Some("sign-in".to_owned())),
        _ => (false, None, None),
    };
    let mut u = UiMcpServer {
        name: s.name.clone(),
        // An Anytype server's address is its link's ([`anytype_view`]).
        url: s.url.clone().unwrap_or_default(),
        description: s.description.clone(),
        on: s.on,
        local_network: s.local_network,
        read_only_auto: s.read_only_auto,
        auth_header: s
            .auth
            .as_ref()
            .and_then(|a| a.token_header())
            .map(str::to_owned),
        has_token,
        auth_kind: auth_kind.into(),
        client_id,
        auth_host,
        sign_in_need: None,
        state: String::new(),
        error: None,
        tools: Vec::new(),
        read_only_tools: Vec::new(),
        instructions: None,
        instructions_more: 0,
        skipped: 0,
        shown: None,
        kind: if anytype.is_some() { "anytype" } else { "http" }.into(),
        package: anytype.map(|(p, _)| p.to_owned()),
        tier: anytype.map(|(_, t)| t.name().to_owned()),
        anytype_state: None,
        anytype_line: None,
    };
    McpView::of(state, &s.name, s.on).apply(&mut u, sign_in_need.clone());
    (u, sign_in_need)
}

/// Where an MCP or provider change writes tokens, keys and grants: the running agent's stores,
/// or, with no agent in the slot, the data directory's own (the caller holds `boot_lock`, so no
/// boot opens the directory meanwhile; it is unlocked again when this is dropped).
pub(crate) enum McpKeys<'a> {
    Agent(&'a Agent),
    Offline {
        secrets: SecretStore,
        grants: GrantAdmin,
        policy: Arc<PolicyStore>,
        dir: Arc<DataDir>,
    },
}

impl<'a> McpKeys<'a> {
    pub(crate) fn of(agent: Option<&'a Agent>, cfg: &AgentConfig) -> Result<Self, AppError> {
        if let Some(agent) = agent {
            return Ok(Self::Agent(agent));
        }
        let dir = Arc::new(DataDir::open(cfg.data_dir.clone()).map_err(AgentError::from)?);
        let policy = PolicyStore::in_data_dir(dir.clone())?;
        let secrets = SecretStore::open(dir.secrets_file(), cfg.cipher.clone(), policy.clone());
        let grants =
            Broker::new(policy.clone(), Defaults::default(), Arc::new(SystemClock)).admin();
        Ok(Self::Offline {
            secrets,
            grants,
            policy,
            dir,
        })
    }

    /// The secrets extensions declare ([`crate::ext::secrets::current_secrets`]), found as
    /// [`Self::ext_providers`] finds its providers.
    pub(crate) fn declared_secrets(&self) -> Vec<crate::ext::secrets::DeclaredSecret> {
        match self {
            Self::Agent(a) => crate::ext::secrets::current_secrets(a.extensions()),
            Self::Offline { dir, policy, .. } => crate::ext::secrets::current_secrets(
                &crate::ext::ExtensionStore::unswept(dir.clone(), policy.clone()),
            ),
        }
    }

    /// The model providers extensions declare ([`current_ext_providers`]): the running agent's
    /// extension store, or, with no agent, the data directory's own, read without the sweep a
    /// boot makes.
    pub(crate) fn ext_providers(&self) -> Vec<crate::providers::extension::ExtProvider> {
        match self {
            Self::Agent(a) => crate::providers::extension::current_ext_providers(a.extensions()),
            Self::Offline { dir, policy, .. } => {
                crate::providers::extension::current_ext_providers(
                    &crate::ext::ExtensionStore::unswept(dir.clone(), policy.clone()),
                )
            }
        }
    }

    /// The policy store of the agent in the slot, or the data directory's own while none runs
    /// (F2): sign-in audit rows and the install id go through it.
    pub(crate) fn policy(&self) -> &Arc<PolicyStore> {
        match self {
            Self::Agent(a) => a.policy(),
            Self::Offline { policy, .. } => policy,
        }
    }

    /// Every stored secret's binding with its credential's state. Never values.
    pub(crate) fn list(&self) -> Result<Vec<(SecretBinding, CredentialState)>, AppError> {
        let list = match self {
            Self::Agent(a) => a.secrets().list(),
            Self::Offline { secrets, .. } => secrets.list(),
        };
        Ok(list.map_err(AgentError::from)?)
    }

    /// The binding of stored secret `name` (a token or a sign-in), if any. A store that cannot
    /// be read counts as none here; the write that follows reports it.
    fn stored_binding(&self, name: &str) -> Option<SecretBinding> {
        self.list()
            .ok()?
            .into_iter()
            .find(|(b, _)| b.name == name)
            .map(|(b, _)| b)
    }

    /// The non-secret details of the MCP sign-in stored under `name`
    /// ([`crate::mcp::oauth::McpMeta`]); `None` when there is none, it is not an `mcp_oauth`
    /// credential, or the store cannot be read (logged).
    pub(crate) fn mcp_meta(&self, name: &str) -> Option<crate::mcp::oauth::McpMeta> {
        let read = match self {
            Self::Agent(a) => a.secrets().credential(name),
            Self::Offline { secrets, .. } => secrets.credential(name),
        };
        match read {
            Ok(Some((_, Credential::Oauth(c))))
                if c.method == crate::mcp::oauth::MCP_OAUTH_METHOD =>
            {
                crate::mcp::oauth::McpMeta::from_map(c.meta.as_ref()?)
            }
            Ok(_) => None,
            Err(e) => {
                log::warn!(target: LOG, "reading the sign-in {name}: {e}");
                None
            }
        }
    }

    /// The scope granted to sign-in `name` (an MCP server's), space-separated; `None` when
    /// there is none or it records none. A store that cannot be read counts as none.
    pub(crate) fn mcp_scope(&self, name: &str) -> Option<String> {
        let read = match self {
            Self::Agent(a) => a.secrets().credential(name),
            Self::Offline { secrets, .. } => secrets.credential(name),
        };
        match read {
            Ok(Some((_, Credential::Oauth(c))))
                if c.method == crate::mcp::oauth::MCP_OAUTH_METHOD =>
            {
                c.scopes.filter(|s| !s.is_empty()).map(|s| s.join(" "))
            }
            _ => None,
        }
    }

    /// [`SecretStore::put_credential`] (through the agent, which refreshes egress).
    pub(crate) fn put_credential(
        &self,
        binding: SecretBinding,
        credential: Credential,
    ) -> Result<(), AppError> {
        let put = match self {
            Self::Agent(a) => a.secrets().put_credential(binding, credential),
            Self::Offline { secrets, .. } => secrets.put_credential(binding, credential),
        };
        Ok(put.map_err(AgentError::from)?)
    }

    pub(crate) fn set_token(
        &self,
        binding: SecretBinding,
        token: &str,
        local: bool,
    ) -> Result<(), AppError> {
        let set = match (self, local) {
            (Self::Agent(a), false) => a.secrets().set(binding, token),
            (Self::Agent(a), true) => a.secrets().set_on_local_network(binding, token),
            (Self::Offline { secrets, .. }, false) => secrets.set(binding, token),
            (Self::Offline { secrets, .. }, true) => secrets.set_on_local_network(binding, token),
        };
        Ok(set.map_err(AgentError::from)?)
    }

    pub(crate) fn remove_token(&self, name: &str) -> Result<(), AppError> {
        let removed = match self {
            Self::Agent(a) => a.secrets().remove(name),
            Self::Offline { secrets, .. } => secrets.remove(name),
        };
        Ok(removed.map_err(AgentError::from)?)
    }

    /// Dismisses server `server`'s open `McpUnreachable` notices (it was removed or turned
    /// off: nothing more is reported of it).
    fn dismiss_unreachable(&self, server: &str) -> Result<(), AppError> {
        let notices = match self {
            Self::Agent(a) => a.notices(),
            Self::Offline { policy, .. } => policy.notices(),
        }
        .map_err(AgentError::from)?;
        for n in notices {
            if n.kind == NoticeKind::McpUnreachable && n.detail["server"] == server {
                match self {
                    Self::Agent(a) => a.dismiss_notice(n.id),
                    Self::Offline { policy, .. } => policy.dismiss_notice(n.id),
                }
                .map_err(AgentError::from)?;
            }
        }
        Ok(())
    }

    /// Revokes every grant under `/mcp/<server>/`.
    fn revoke_grants(&self, server: &str) -> Result<(), AppError> {
        let under = format!("/mcp/{server}/");
        let revoke = |admin: &GrantAdmin| -> Result<(), AppError> {
            for g in admin.list()? {
                if g.path.as_str().starts_with(&under) {
                    admin.revoke(g.id)?;
                }
            }
            Ok(())
        };
        match self {
            Self::Agent(a) => revoke(&a.grants()),
            Self::Offline { grants, .. } => revoke(grants),
        }
    }
}
