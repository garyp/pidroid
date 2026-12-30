//! What crosses to the Flutter UI (flutter_rust_bridge, `rust_input: crate::ui::api`). Plain
//! structs and plain enums only, integers as `i64` (no enums with data, no `u64`/`usize`:
//! Global Constraints, frb).
//!
//! The JNI `init` owns the [`App`] and the core's tokio runtime and hands both to [`attach`]
//! once. frb runs every async function here on that runtime: [`FLUTTER_RUST_BRIDGE_HANDLER`]
//! is frb's documented custom handler (frb's default one with its async runtime replaced by
//! [`CoreAsyncRuntime`]), so frb starts no tokio runtime of its own. Each `watch_*` spawns
//! [`pump`] there.

pub mod approval;
pub mod types;

use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use flutter_rust_bridge::for_generated::SimpleThreadPool;
use flutter_rust_bridge::handler::{NoOpErrorListener, SimpleExecutor, SimpleHandler};
use flutter_rust_bridge::{frb, BaseAsyncRuntime, JoinHandle};
use tokio::sync::watch;

use crate::agent::{AgentError, SubmitOutcome};
use crate::app::{App, AppError, AppStatus};
use crate::broker::capability::card_unsafe;
use crate::broker::BrokerError;
use crate::frb_generated::StreamSink;
use crate::mcp::McpError;
use crate::models::AgentChoice;
use crate::providers::custom::ProvidersError;
use crate::skills::SkillsError;
use crate::surfaces::SurfaceError;
use crate::templates::TemplatesError;
use types::{
    UiAgentChoice, UiAnytypeFind, UiAnytypeServerInput, UiAudit, UiBudget, UiBugReportFile,
    UiCommand, UiConversation, UiConversationMeta, UiConversationSearch, UiCustomProviderInput,
    UiDebugInfo, UiDeclaredSecret, UiDeviceSource, UiDiffFile, UiDiffLine, UiDiffOf, UiDiffSummary,
    UiDraft, UiEntryText, UiExportFile, UiExtension, UiFetchedModels, UiGrant, UiImport,
    UiImportResult, UiInbox, UiJsBuildStatus, UiJsGeneration, UiJsVersion, UiLive, UiMcpServer,
    UiMcpServerInput, UiMedia, UiMediaKind, UiModel, UiOpenLink, UiProvider, UiRendererMessage,
    UiReturnedSend, UiRunNotice, UiScope, UiSecret, UiSignIn, UiSignInState, UiSkill, UiSkillFetch,
    UiSkillReview, UiSlots, UiSurface, UiSurfaceInput, UiTemplate, UiTextPreview, UiToolView,
};

/// Most audit rows [`activity`] returns.
const MAX_ACTIVITY: i32 = 1_000;

/// The core's state as the UI shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct UiStatus {
    /// `paused`, `starting`, `running` or `failed`.
    pub status: String,
    pub error: Option<String>,
    /// How long the last agent start took.
    pub boot_ms: Option<f64>,
    /// The last wake plan runs the foreground service.
    pub service: bool,
    /// The last wake plan's alarm (epoch ms).
    pub alarm_at_ms: Option<i64>,
}

/// How a submission ended (P19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiSubmitStatus {
    Answered,
    /// The turn waits on an approval or a later wake.
    Parked,
    /// The input was admitted, then its run failed: `error` says why. Nothing to submit again
    /// (the input is in the conversation; its Retry continues it).
    Failed,
    /// A surface's message became no turn ([`submit_ui_message`]).
    Dropped,
    /// The user stopped the turn ([`stop_turn`]): the runtime's `Unanswered: aborted`. Not a
    /// failure; the transcript shows it as `Stopped.`.
    Stopped,
    /// The message was taken out of the queue (Stop, Take back) before it was sent; the composer takes it back.
    Withdrawn,
}

/// What [`submit`] and [`submit_ui_message`] return. An error thrown instead means nothing was
/// admitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSubmitResult {
    pub status: UiSubmitStatus,
    /// Why the run failed (`Failed` only).
    pub error: Option<String>,
}

/// A submission's outcome for the UI: an `Unanswered: …` runtime error (the input was
/// admitted, then the run failed) is `Failed`, or `Stopped` when its reason is `aborted` (Stop);
/// every other error stays an error.
fn submit_result(r: Result<SubmitOutcome, AppError>) -> Result<UiSubmitResult, AppError> {
    let status = match r {
        Ok(SubmitOutcome::Answered) => UiSubmitStatus::Answered,
        Ok(SubmitOutcome::Parked) => UiSubmitStatus::Parked,
        Ok(SubmitOutcome::Dropped) => UiSubmitStatus::Dropped,
        Ok(SubmitOutcome::Withdrawn) => UiSubmitStatus::Withdrawn,
        // The turn is recovered and runs on, so the UI reports nothing, as for a parked one.
        Ok(SubmitOutcome::Interrupted) => UiSubmitStatus::Parked,
        Err(e) => match super::app::run_failure(&e) {
            Some(reason) if reason == "aborted" || reason.starts_with("aborted: ") => {
                UiSubmitStatus::Stopped
            }
            Some(error) => {
                return Ok(UiSubmitResult {
                    status: UiSubmitStatus::Failed,
                    error: Some(error),
                })
            }
            None => return Err(e),
        },
    };
    Ok(UiSubmitResult {
        status,
        error: None,
    })
}

/// A refused or failed call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiError {
    /// `not_running`, `already_answered`, `invalid`, `provider_key` (a provider key cannot be
    /// removed from Secrets; remove it in Providers), `limit`, `refused` (surface media no grant allows; the message is
    /// the capability), `model_unavailable` (the default model or the conversation's cannot be
    /// used: none chosen, its provider removed or without a key, or pi-ai no longer lists it;
    /// the message is the reason, and the user picks another) or `failed` (a sign-in failure carries
    /// `Sign-in failed: <reason>`).
    pub code: String,
    pub message: String,
}

impl UiError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for UiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for UiError {}

impl From<AppError> for UiError {
    fn from(e: AppError) -> Self {
        let code = match &e {
            AppError::NotRunning(status) => {
                return Self::new(
                    "not_running",
                    format!("PiDroid is not running ({})", status.name()),
                )
            }
            AppError::Broker(BrokerError::AlreadyAnswered(_)) => "already_answered",
            AppError::Invalid(_)
            | AppError::Mcp(McpError::Invalid(_))
            | AppError::Providers(ProvidersError::Invalid(_))
            | AppError::Broker(BrokerError::InvalidGrant(_))
            | AppError::Surface(SurfaceError::Invalid(_) | SurfaceError::NotFound(_)) => "invalid",
            AppError::Agent(AgentError::Skills(
                SkillsError::NotOn(_)
                | SkillsError::NotFound(_)
                | SkillsError::NotASkill(_)
                | SkillsError::ChangedWhileReviewing
                | SkillsError::ProposalChanged
                | SkillsError::StillComparing
                | SkillsError::NotImportable(_)
                | SkillsError::PackageRefused(_)
                | SkillsError::Fetch(_),
            ))
            | AppError::Agent(AgentError::Templates(TemplatesError::NotFound(_))) => "invalid",
            AppError::Surface(SurfaceError::Full | SurfaceError::TooLarge(_))
            | AppError::LimitExceeded(_)
            | AppError::ChatListFull
            | AppError::Agent(AgentError::Skills(SkillsError::InvokeTooLarge { .. }))
            | AppError::Agent(AgentError::Templates(TemplatesError::TooLarge(_)))
            | AppError::Agent(AgentError::CannotWait(_)) => "limit",
            AppError::ProviderKey(_) => "provider_key",
            AppError::Refused(_) => "refused",
            AppError::ModelUnavailable { .. } => "model_unavailable",
            _ => "failed",
        };
        // The readable text for the user; `Display` stays for logs.
        Self::new(code, e.user_message())
    }
}

/// The core [`attach`] installed.
struct Attached {
    app: Arc<App>,
    rt: tokio::runtime::Handle,
}

static ATTACHED: OnceLock<Attached> = OnceLock::new();

/// Installs the process's [`App`] and the core runtime's handle; the JNI `init` calls it once.
/// A second call changes nothing.
#[frb(ignore)]
pub fn attach(app: Arc<App>, rt: tokio::runtime::Handle) {
    if ATTACHED.set(Attached { app, rt }).is_err() {
        log::warn!("ui: attach called twice; kept the first App");
    }
}

/// Why the last JNI `init` installed no core; every call reports it while none is attached.
static INIT_FAILURE: Mutex<Option<String>> = Mutex::new(None);

/// Records why the JNI `init` failed, so the UI shows the reason rather than a bare "not
/// initialized".
#[frb(ignore)]
pub fn set_init_failure(reason: String) {
    *INIT_FAILURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
}

fn attached() -> Result<&'static Attached, UiError> {
    ATTACHED.get().ok_or_else(|| {
        let reason = INIT_FAILURE.lock().unwrap_or_else(|e| e.into_inner());
        match reason.as_deref() {
            Some(r) => UiError::new("not_running", format!("PiDroid's core did not start: {r}")),
            None => UiError::new("not_running", "PiDroid's core is not initialized"),
        }
    })
}

/// frb's handler (frb docs, "Customize handler"; the codegen uses this one in place of
/// `frb_generated_default_handler!()`): frb's default handler and thread pool, with its async
/// runtime replaced by [`CoreAsyncRuntime`].
///
/// Re-check this on every flutter_rust_bridge upgrade: frb says the handler API may break
/// across minor versions, so compare it with the new `frb_generated_default_handler!()`.
#[frb(ignore)]
pub static FLUTTER_RUST_BRIDGE_HANDLER: LazyLock<
    SimpleHandler<
        SimpleExecutor<NoOpErrorListener, SimpleThreadPool, CoreAsyncRuntime>,
        NoOpErrorListener,
    >,
> = LazyLock::new(|| {
    // As frb's default handler checks.
    assert_eq!(
        crate::frb_generated::FLUTTER_RUST_BRIDGE_CODEGEN_VERSION,
        flutter_rust_bridge::for_generated::FLUTTER_RUST_BRIDGE_RUNTIME_VERSION,
        "flutter_rust_bridge's codegen and runtime versions differ",
    );
    SimpleHandler::new(
        SimpleExecutor::new(
            NoOpErrorListener,
            SimpleThreadPool::default(),
            CoreAsyncRuntime,
        ),
        NoOpErrorListener,
    )
});

/// frb's async runtime (`BaseAsyncRuntime`, frb docs "Asynchronous Rust"): the core runtime
/// [`attach`] installed. Before that (or when the JNI `init` failed) a one-worker runtime,
/// built on first use, where every call only reports `not_running`.
#[frb(ignore)]
pub struct CoreAsyncRuntime;

impl BaseAsyncRuntime for CoreAsyncRuntime {
    fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        spawn_on(ATTACHED.get().map(|core| &core.rt), future)
    }
}

/// Spawns `future` on `core`, or on the fallback runtime when there is none.
fn spawn_on<F>(core: Option<&tokio::runtime::Handle>, future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    static FALLBACK: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("pidroid-frb-fallback")
            .build()
            .expect("the frb fallback runtime")
    });
    match core {
        Some(rt) => rt.spawn(future),
        None => FALLBACK.spawn(future),
    }
}

/// Runs `f`'s future (already on the core runtime: [`CoreAsyncRuntime`]).
async fn run<T, Fut>(f: impl FnOnce(Arc<App>) -> Fut) -> Result<T, UiError>
where
    Fut: Future<Output = Result<T, AppError>>,
{
    let core = attached()?;
    caught(f(core.app.clone())).await
}

/// `fut`'s result, a panic in it as `UiError("failed")`, so pages that catch `UiError` show
/// it (frb would otherwise throw a `PanicException`).
async fn caught<T>(fut: impl Future<Output = Result<T, AppError>>) -> Result<T, UiError> {
    use futures::FutureExt;
    match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
        Ok(r) => r.map_err(UiError::from),
        Err(_) => Err(UiError::new(
            "failed",
            "PiDroid's core hit an internal error",
        )),
    }
}

/// Sends `rx`'s current value, then each change (`watch` coalesces), until `send` returns
/// `false` (the Dart stream is closed) or the sender is gone. No throttle of its own: the
/// runtime's `UI_PUSH_MS` is the only one (P4).
pub(crate) async fn pump<T: Clone>(mut rx: watch::Receiver<T>, mut send: impl FnMut(T) -> bool) {
    loop {
        let v = rx.borrow_and_update().clone();
        if !send(v) {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// Spawns [`pump`] on the core runtime.
fn spawn_pump<T>(
    rx: watch::Receiver<T>,
    send: impl FnMut(T) -> bool + Send + 'static,
) -> Result<(), UiError>
where
    T: Clone + Send + Sync + 'static,
{
    attached()?.rt.spawn(pump(rx, send));
    Ok(())
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn status_of(app: &App, status: &AppStatus) -> UiStatus {
    let plan = app.last_plan();
    UiStatus {
        status: status.name().into(),
        error: match status {
            AppStatus::Failed(e) => Some(e.clone()),
            _ => None,
        },
        boot_ms: app.boot_ms(),
        service: plan.is_some_and(|p| p.service),
        alarm_at_ms: plan.and_then(|p| p.alarm_at_ms).map(to_i64),
    }
}

/// The status now.
#[frb(sync)]
pub fn ui_status() -> Result<UiStatus, UiError> {
    let core = attached()?;
    Ok(status_of(&core.app, &core.app.status()))
}

/// The status, then each change.
pub fn watch_status(sink: StreamSink<UiStatus>) -> Result<(), UiError> {
    let app = attached()?.app.clone();
    let rx = app.watch_status();
    spawn_pump(rx, move |s| sink.add(status_of(&app, &s)).is_ok())
}

/// The load of PiDroid's JavaScript (the first start on a phone builds it; later starts read it
/// from a cache), then each change.
pub fn js_build_status(sink: StreamSink<UiJsBuildStatus>) -> Result<(), UiError> {
    let rx = attached()?.app.js_status().watch();
    spawn_pump(rx, move |s| sink.add(UiJsBuildStatus::from(&s)).is_ok())
}

/// Tries the load of PiDroid's JavaScript again after a `Failed` one the status called
/// retryable; the status after. While the app is not `Failed` it changes nothing.
pub async fn retry_js_build() -> Result<UiStatus, UiError> {
    run(|app| async move {
        let status = app.retry_boot().await;
        Ok(status_of(&app, &status))
    })
    .await
}

/// The conversation, then each change.
pub fn watch_conversation(sink: StreamSink<UiConversation>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_conversation();
    spawn_pump(rx, move |c| sink.add((*c).clone()).is_ok())
}

/// The live state, then each change.
pub fn watch_live(sink: StreamSink<UiLive>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_live();
    spawn_pump(rx, move |l| sink.add((*l).clone()).is_ok())
}

/// The Inbox, then each change.
pub fn watch_inbox(sink: StreamSink<UiInbox>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_inbox();
    spawn_pump(rx, move |i| sink.add((*i).clone()).is_ok())
}

/// The installed extensions, then each change.
pub fn watch_extensions(sink: StreamSink<Vec<UiExtension>>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_extensions();
    spawn_pump(rx, move |l| sink.add((*l).clone()).is_ok())
}

/// Home's pinned surfaces, then each change.
pub fn watch_home(sink: StreamSink<Vec<UiSurface>>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_home();
    spawn_pump(rx, move |h| sink.add((*h).clone()).is_ok())
}

/// What conversation `conversation_id` shows in the chat screen's UI slots, then each change
/// (at most one push per 250 ms; the newest state always arrives; a push may repeat the state). `invalid`: not a
/// conversation id.
pub fn watch_ui_slots(conversation_id: String, sink: StreamSink<UiSlots>) -> Result<(), UiError> {
    let a = attached()?;
    a.app.watch_ui_slots(&conversation_id, &a.rt, move |s| {
        sink.add((*s).clone()).is_ok()
    })?;
    Ok(())
}

/// The transient messages of extension runs (a run's `ctx.ui.notify` text, or why it failed),
/// as they are sent, for any conversation; none is stored or repeated.
pub fn watch_run_notices(sink: StreamSink<UiRunNotice>) -> Result<(), UiError> {
    let a = attached()?;
    let mut rx = a.app.watch_run_notices();
    let app = a.app.clone();
    a.rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(n) => {
                    if sink.add(n.clone()).is_err() {
                        // The engine that watched is gone: what it has not taken waits for the next.
                        app.hand_back_run_notices(n, rx);
                        return;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
    Ok(())
}

/// The conversation list (pinned first, then the most recently updated), then each change.
/// Titles are untrusted plain text.
pub fn watch_conversations(sink: StreamSink<Vec<UiConversationMeta>>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_conversations();
    spawn_pump(rx, move |l| sink.add((*l).clone()).is_ok())
}

/// Creates a conversation on `agent` (a pick from the required picker; not stored as the
/// default; its `available` is ignored), else on the stored default, and opens it; returns its
/// id. `invalid`: a pick Rust refuses. `model_unavailable` (nothing created; the message is the
/// reason, Rust text): no default stored, the provider removed or without a key, or a model
/// pi-ai does not list. The user picks one ([`set_default_agent`] or a pick here). `folder` is
/// its working directory (`None`: one of its own, `/workspace/conversations/<date>-<id>`);
/// `invalid` for one that is not a folder in `/workspace`, `/files` or a shared folder.
/// `limit` (nothing created): the conversation list is full.
pub async fn new_conversation(
    agent: Option<UiAgentChoice>,
    folder: Option<String>,
) -> Result<String, UiError> {
    let agent = agent.map(|a| AgentChoice {
        provider: a.provider,
        model_id: a.model_id,
        thinking_level: a.thinking_level,
    });
    run(|app| async move { app.new_conversation_in(agent, folder).await }).await
}

/// Sets conversation `conversation_id`'s working directory from its next request; returns it
/// normalized. `invalid`: a bad id, a busy conversation, a folder that is not a folder in
/// `/workspace`, `/files` or a shared folder, `no such conversation`.
pub async fn set_conversation_folder(
    conversation_id: String,
    folder: String,
) -> Result<String, UiError> {
    run(move |app| async move { app.set_conversation_folder(&conversation_id, &folder).await })
        .await
}

/// The folders the Folder row of conversation `conversation_id` offers before the shared ones:
/// its own, `/workspace`, then the folders directly under `/files/repos` (where the `git`
/// tool's clones go), by name.
pub async fn folder_choices(conversation_id: String) -> Result<Vec<String>, UiError> {
    run(move |app| async move { Ok(app.folder_choices(&conversation_id).await) }).await
}

/// pi-ai's chat models of the usable providers (built-ins in table order, then custom
/// providers by name), with their thinking levels and provider names. Needs the running agent.
pub async fn models() -> Result<Vec<UiModel>, UiError> {
    run(|app| async move { app.models().await }).await
}

/// Whether any provider is usable. Needs the running agent.
pub async fn has_usable_provider() -> Result<bool, UiError> {
    run(|app| async move { app.has_usable_provider().await }).await
}

/// Sets conversation `conversation_id`'s provider, model and thinking level from its next
/// request (the level clamped to the model's). `invalid`: a bad id, an unknown provider or
/// level, `unknown model <id>`, `no such conversation`.
pub async fn configure_conversation(
    conversation_id: String,
    provider: String,
    model_id: String,
    thinking_level: String,
) -> Result<(), UiError> {
    run(move |app| async move {
        app.configure_conversation(&conversation_id, &provider, &model_id, &thinking_level)
            .await
    })
    .await
}

/// The provider, model and level new conversations start from (Settings), and whether the
/// model is still in [`models`] (`available: false`: [`new_conversation`] without a pick is
/// `model_unavailable` until the user picks another). No default stored: every field empty,
/// `thinking_level` `off`, `available` false. Needs the running agent.
pub async fn default_agent() -> Result<UiAgentChoice, UiError> {
    run(|app| async move {
        Ok(match app.default_agent().await? {
            Some((c, available)) => UiAgentChoice {
                provider: c.provider,
                model_id: c.model_id,
                thinking_level: c.thinking_level,
                available,
            },
            None => UiAgentChoice {
                provider: String::new(),
                model_id: String::new(),
                thinking_level: "off".into(),
                available: false,
            },
        })
    })
    .await
}

/// Stores the default new conversations start from (the level clamped to the model's);
/// existing conversations keep theirs. `invalid` as [`configure_conversation`]. Needs the
/// running agent.
pub async fn set_default_agent(
    provider: String,
    model_id: String,
    thinking_level: String,
) -> Result<(), UiError> {
    run(move |app| async move {
        app.set_default_agent(&provider, &model_id, &thinking_level)
            .await
    })
    .await
}

/// Shows conversation `id` (the feed and the composer follow it). `invalid`: not listed.
pub async fn open_conversation(id: String) -> Result<(), UiError> {
    run(|app| async move { app.open_conversation(&id).await }).await
}

/// Renames, pins and/or archives conversation `id`. `invalid`: not listed, or a title that is empty,
/// over 200 bytes or not one plain line.
pub async fn set_conversation_meta(
    id: String,
    title: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
) -> Result<(), UiError> {
    run(|app| async move {
        app.set_conversation_meta(&id, title, pinned, archived)
            .await
    })
    .await
}

/// The listed conversations with a message (and no title) holding every word of `query`, each
/// with an excerpt of the latest such message. A newer search ends an older one.
pub async fn search_conversations(query: String) -> Result<UiConversationSearch, UiError> {
    run(|app| async move { app.search_conversations(&query).await }).await
}

/// Loads a page of earlier entries; `false` when nothing was added.
pub async fn load_earlier() -> Result<bool, UiError> {
    run(|app| async move { app.load_earlier().await }).await
}

/// Loads a page of later entries, for a conversation shown at an earlier part
/// (`UiConversation::has_later`); `false` when nothing was added.
pub async fn load_later() -> Result<bool, UiError> {
    run(|app| async move { app.load_later().await }).await
}

/// Shows the newest end of the conversation shown again.
pub async fn show_latest() -> Result<(), UiError> {
    run(|app| async move {
        app.show_latest();
        Ok(())
    })
    .await
}

/// A piece of the whole text of the item keyed `key` of the conversation shown, from `offset`
/// (0, or the piece's `next`): for an item whose text the feed cut.
pub async fn entry_text(key: String, offset: i64) -> Result<UiEntryText, UiError> {
    run(|app| async move { app.entry_text(&key, offset).await }).await
}

/// A piece of the whole text behind a cut value of the waiting approval `id`'s card
/// ([`crate::app::App::approval_text`]), from `offset` (0, or the piece's `next`). `field` is
/// `"agent_says"` or one of the card's field names.
pub async fn approval_text(id: String, field: String, offset: i64) -> Result<UiEntryText, UiError> {
    run(|app| async move { app.approval_text(&id, &field, offset).await }).await
}

/// Makes conversation `conversation_id`'s entry `entry_id` (`UiConversationHit.entry_id`)
/// part of the conversation shown, loading the pages around it; `false` when it cannot be
/// reached.
pub async fn show_entry(conversation_id: String, entry_id: String) -> Result<bool, UiError> {
    run(|app| async move { app.show_entry(&conversation_id, &entry_id).await }).await
}

/// Submits composer text to conversation `conversation_id` (the one on screen when Send was
/// tapped; an empty one is `invalid`, an unknown one `failed`) with `attachments` (the VFS paths [`import_attachment`] returned, at
/// most 8), `skill` (a skill the picker offered: [`UiSkill`]s whose state is `on`) and
/// `template` (a prompt template the picker offered: a [`UiTemplate`]'s name), and waits until
/// it is answered or parks. A skill that is not on now is `invalid` (`NotFound: no skill named
/// <name> is on`), one over 128 KiB `limit`; a template that is not there now is `invalid`
/// (`NotFound: no prompt named <name>`), an expansion over 256 KiB `limit`; nothing is admitted
/// then. An admitted input whose run fails is `Failed` (with the reason), not an error.
pub async fn submit(
    conversation_id: String,
    text: String,
    attachments: Vec<String>,
    skill: Option<String>,
    template: Option<String>,
) -> Result<UiSubmitResult, UiError> {
    run(|app| async move {
        submit_result(
            app.submit_composer(&conversation_id, &text, attachments, skill, template)
                .await,
        )
    })
    .await
}

/// Conversation `conversation_id`'s composer draft as last stored, without the attachments whose files are gone;
/// `None` when it has none. `invalid`: not a conversation.
pub async fn composer_draft(conversation_id: String) -> Result<Option<UiDraft>, UiError> {
    run(|app| async move { app.composer_draft(&conversation_id).await }).await
}

/// Stores `draft` as conversation `conversation_id`'s, so it outlives the process; an empty one removes it.
/// `invalid`: not a conversation.
pub async fn set_composer_draft(conversation_id: String, draft: UiDraft) -> Result<(), UiError> {
    run(|app| async move { app.set_composer_draft(&conversation_id, draft).await }).await
}

/// Take back: withdraws waiting message `send_id` ([`UiWaiting::id`](types::UiWaiting)) of conversation
/// `conversation_id`; `false` when it has already been sent. It then shows as `Returned`.
pub async fn take_back(conversation_id: String, send_id: String) -> Result<bool, UiError> {
    run(|app| async move { app.take_back(&conversation_id, &send_id).await }).await
}

/// The withdrawn messages of conversation `conversation_id` its draft does not hold yet, in send order.
pub async fn returned_sends(conversation_id: String) -> Result<Vec<UiReturnedSend>, UiError> {
    run(|app| async move { app.returned_sends(&conversation_id).await }).await
}

/// Stores `draft`, which now holds the returned messages `ids`, and forgets them.
pub async fn take_returned(
    conversation_id: String,
    draft: UiDraft,
    ids: Vec<String>,
) -> Result<(), UiError> {
    run(|app| async move { app.take_returned(&conversation_id, draft, ids).await }).await
}

/// The prompt templates in `/files/prompts` for the composer's Prompts section, by name
/// (untrusted text, capped and cleaned: show it inside `AgentContentFrame`). `not_running`
/// while PiDroid starts.
pub async fn prompt_templates() -> Result<Vec<UiTemplate>, UiError> {
    run(|app| async move { app.prompt_templates().await }).await
}

/// Conversation [conversation_id] as one Markdown file, staged in the cache's `export/`
/// directory (emptied first) for the host's Save (`copyToTarget`) or Share (`shareFile`).
/// [exported_at] is the phone's local time, `yyyy-mm-dd hh:mm`. Errors: `not_running` while
/// PiDroid starts; `invalid` for a bad id or time, or an unknown conversation; `limit`
/// (`LimitExceeded: the conversation is over 8 MiB as Markdown`).
pub async fn export_markdown(
    conversation_id: String,
    exported_at: String,
) -> Result<UiExportFile, UiError> {
    run(|app| async move { app.export_markdown(&conversation_id, &exported_at).await }).await
}

/// Conversation `conversation_id` as a bug report for Share: a `.zip` of its stored rows, secrets
/// replaced by `[redacted]` ([`crate::app::App::export_bug_report`]), staged like
/// [`export_markdown`]'s file. [exported_at] is the phone's local time, `yyyy-mm-dd hh:mm`;
/// [version_name], [version_code] and [platform] are the host's, for the manifest. Errors:
/// `not_running`, `invalid` (a bad id or time, an unknown conversation), `limit` (over 64 MiB
/// compressed).
pub async fn export_bug_report(
    conversation_id: String,
    exported_at: String,
    version_name: String,
    version_code: i64,
    platform: String,
) -> Result<UiBugReportFile, UiError> {
    run(|app| async move {
        app.export_bug_report(
            &conversation_id,
            &exported_at,
            crate::ui::debug_info::HostInfo {
                version_name,
                version_code,
                platform,
            },
        )
        .await
    })
    .await
}

/// The build's and the phone's debug facts for Settings → Diagnostics: the same
/// [`crate::ui::debug_info::collect`] the bug report's manifest holds. Nothing secret.
#[frb(sync)]
pub fn debug_info(
    version_name: String,
    version_code: i64,
    platform: String,
) -> Result<UiDebugInfo, UiError> {
    let core = attached()?;
    Ok(crate::ui::debug_info::collect(
        &crate::ui::debug_info::HostInfo {
            version_name,
            version_code,
            platform,
        },
        &core.app.data_dir(),
    ))
}

/// Whether this build runs the trusted process ([`crate::trusted_supervisor::ENABLED`]), so that
/// a bug report holds its record.
#[frb(sync)]
pub fn trusted_process_enabled() -> bool {
    crate::trusted_supervisor::ENABLED
}

/// Sends a surface's action or renderer error ([`UiRendererMessage`]: a2ui_core's
/// `ActionMessage`/`ErrorMessage` JSON and the host context) to the agent as a turn, and waits
/// until it is answered or parks; `dropped` when it became no turn. Throws `invalid` for a
/// message over 16 KiB, not v1.0, not one action or one error, an action name over 128 bytes or
/// a bad surface key.
pub async fn submit_ui_message(m: UiRendererMessage) -> Result<UiSubmitResult, UiError> {
    run(|app| async move { submit_result(app.submit_ui_message(m).await) }).await
}

/// A tap on a notification the agent's task posted with a `tap` (`/device/notify`): hands `key` to
/// task `task_id` as a signal. A finished or unknown task, or a key it does not wait on, is no
/// error. `invalid` for a `task_id` that is not a decimal id or a `key` outside 16-64 characters
/// of `[A-Za-z0-9_-]`.
pub async fn notification_tapped(task_id: String, key: String) -> Result<(), UiError> {
    run(|app| async move { app.notification_tapped(&task_id, &key).await.map(|_| ()) }).await
}

/// The commands the extensions registered, for the composer's `/` sheet (its Commands section,
/// before the prompts): each one's `id` for [`run_command`], its `label` (`/review`; when two
/// extensions register `review`, `/review:1` and `/review:2` in load order), its description
/// (untrusted text: show it inside `AgentContentFrame`) and its extension. The list the runtime
/// last reported, also while PiDroid is suspended or starting; empty before PiDroid first runs.
pub fn commands() -> Result<Vec<UiCommand>, UiError> {
    Ok(attached()?.app.commands())
}

/// Runs command `id` (a [`UiCommand`]'s) in conversation `conversation_id`, with `args` the text
/// typed after it, and returns once the run has started. Throws `invalid` for a command no longer
/// listed, args over 64 KiB, or an unknown conversation; `not_running` while PiDroid starts.
pub async fn run_command(conversation_id: String, id: String, args: String) -> Result<(), UiError> {
    run(|app| async move { app.run_command(&conversation_id, &id, &args).await }).await
}

/// Moves the file Kotlin staged at `src` (directly inside the app's attachments staging
/// directory, F3) into `/inbox/<kind>/<conversation_id>/…` under `name` sanitized; `kind` is
/// `attachments` (the only kind: share-in is deferred to after v1), `conversation_id` the
/// conversation shown, whose submissions alone take the file. Returns its VFS path, which
/// [`submit`] takes while that conversation is shown. A refusal moves nothing: the caller
/// deletes `src`.
pub async fn import_attachment(
    kind: String,
    conversation_id: String,
    name: String,
    src: String,
) -> Result<String, UiError> {
    run(|app| async move {
        app.import_attachment(&kind, &conversation_id, &name, std::path::Path::new(&src))
            .await
    })
    .await
}

/// Stages surface media `src` (an absolute VFS path, an `http(s)` URL or a `data:` URL) as a
/// file in the app cache and returns it; never asks. `refused` (message: the capability, e.g.
/// `net:https://a.example`), `limit` (too large), `invalid` (not an allowed type) or `failed`.
pub async fn media(src: String, kind: UiMediaKind) -> Result<UiMedia, UiError> {
    run(|app| async move { app.media(&src, kind.into()).await }).await
}

/// Opens a link from a surface (`openUrl`): `opened`, `denied`, or `ask` with the pending
/// approval's id, which the shell shows at once. `invalid` for a URL that is not an absolute
/// URI of at most 8 KiB; `failed` with the device's message (no app opens it).
pub async fn open_link(url: String) -> Result<UiOpenLink, UiError> {
    run(|app| async move { app.open_link(&url).await }).await
}

/// Every provider for Settings → Providers: the built-ins in table order, then the custom
/// providers by name, each with its Rust-worded status. Never a key.
pub async fn providers() -> Result<Vec<UiProvider>, UiError> {
    run(|app| async move { app.providers().await }).await
}

/// Stores `key` as provider `provider`'s API key (a built-in id, or `custom-<name>`), booting
/// the agent when it is not running. The key is moved into `Zeroizing` as the call's first step
/// and never returned. `invalid`: an unknown provider or a key over the rule.
pub async fn set_provider_key(provider: String, key: String) -> Result<UiStatus, UiError> {
    run(|app| async move {
        let key = zeroize::Zeroizing::new(key);
        let status = app.set_provider_key(&provider, &key).await?;
        Ok(status_of(&app, &status))
    })
    .await
}

/// Removes provider `provider`'s credential. `invalid`: an unknown provider.
pub async fn remove_provider_credential(provider: String) -> Result<(), UiError> {
    run(|app| async move { app.remove_provider_credential(&provider).await }).await
}

/// Adds (`input.original` unset) or edits a custom provider, and stores `key` when one is
/// given (`None` or empty keeps the saved key). `invalid` with the Copy table's save errors;
/// `failed` with `Provider saved, but the key could not be stored: <reason>. Enter it again.`
/// The key is moved into `Zeroizing` as the call's first step and never returned.
pub async fn save_custom_provider(
    input: UiCustomProviderInput,
    key: Option<String>,
) -> Result<UiStatus, UiError> {
    run(|app| async move {
        let key = key.map(zeroize::Zeroizing::new);
        let (provider, original) = crate::ui::providers::custom_of(input);
        let status = app.save_custom_provider(provider, original, key).await?;
        Ok(status_of(&app, &status))
    })
    .await
}

/// Deletes custom provider `name` with its key. `invalid`: no such provider.
pub async fn delete_custom_provider(name: String) -> Result<(), UiError> {
    run(|app| async move { app.delete_custom_provider(&name).await }).await
}

/// Lists custom provider `name`'s models from its server. `failed` with `Could not fetch
/// models: <reason>`; `not_running` while stopped. The ids are checked and cleaned in Rust.
pub async fn fetch_provider_models(name: String) -> Result<UiFetchedModels, UiError> {
    run(|app| async move {
        let got = app.fetch_provider_models(&name).await?;
        Ok(UiFetchedModels {
            ids: got
                .ids
                .into_iter()
                .map(|id| id.chars().filter(|c| !card_unsafe(*c)).collect())
                .collect(),
            unsupported: got.unsupported,
            truncated: got.truncated,
        })
    })
    .await
}

/// Fetches extension provider `provider`'s model list again and returns when the running agent has it.
/// `not_running` while stopped; `invalid` for an id no extension provider has; `failed` with
/// `Could not refresh models: <reason>` (the previous list stays).
pub async fn refresh_provider_models(provider: String) -> Result<(), UiError> {
    run(|app| async move { app.refresh_provider_models(&provider).await }).await
}

/// Adds models `ids` to custom provider `name`, each with default fields; returns how many.
/// `invalid` past 200 models, for a bad or duplicate id or an unknown provider.
pub async fn add_provider_models(name: String, ids: Vec<String>) -> Result<u32, UiError> {
    run(|app| async move { app.add_provider_models(&name, ids).await }).await
}

/// Starts signing in to built-in provider `provider` with its OAuth method `method`, ending any
/// running sign-in; returns the authorize URL for Kotlin to open. `invalid`: an unknown provider
/// or a method that is not a sign-in. `failed` carries `Sign-in failed: <reason>` (a busy port).
pub async fn start_sign_in(provider: String, method: String) -> Result<UiSignIn, UiError> {
    run(|app| async move {
        app.start_sign_in(&provider, &method)
            .await
            .map(UiSignIn::from)
    })
    .await
}

/// Sign-in `id`'s state, then each change; the stream ends after a terminal state. `invalid`:
/// an unknown or ended id.
pub fn watch_sign_in(id: String, sink: StreamSink<UiSignInState>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_sign_in(&id)?;
    spawn_pump(rx, move |s| {
        let s = UiSignInState::from(s);
        let terminal = s.is_terminal();
        sink.add(s).is_ok() && !terminal
    })
}

/// The paste fallback: completes sign-in `id` with the address the browser ended on. `failed`
/// with `Sign-in failed: the pasted address is not this sign-in's` (the sign-in keeps waiting).
pub async fn finish_sign_in(id: String, callback_url: String) -> Result<(), UiError> {
    run(|app| async move { app.finish_sign_in(&id, &callback_url).await }).await
}

/// Cancels sign-in `id`; `no_browser`: Kotlin could not open the URL (the sign-in then fails
/// with `Sign-in failed: no browser`). Nothing for an unknown or ended id.
#[frb(sync)]
pub fn cancel_sign_in(id: String, no_browser: bool) -> Result<(), UiError> {
    attached()?.app.cancel_sign_in(&id, no_browser);
    Ok(())
}

/// Starts signing in to MCP server `server` (Phase 5), ending any running sign-in: discovery,
/// the listener and the client, then the authorize URL, which Flutter confirms with
/// `auth_host` before the host opens it. `invalid`: an unknown server or one that does not
/// sign in. `failed` carries `Sign-in failed: <reason>`, or `Sign-in cancelled.` after
/// [`cancel_mcp_sign_in_start`]. Watch, finish and cancel it as a provider's sign-in.
pub async fn start_mcp_sign_in(server: String) -> Result<UiSignIn, UiError> {
    run(|app| async move { app.start_mcp_sign_in(&server).await.map(UiSignIn::from) }).await
}

/// Cancels an MCP sign-in start still finding the server's sign-in page (P8); nothing when none
/// runs.
#[frb(sync)]
pub fn cancel_mcp_sign_in_start() -> Result<(), UiError> {
    attached()?.app.cancel_mcp_sign_in_start();
    Ok(())
}

/// Signs out of MCP server `server`: its sign-in is deleted and it keeps signing in (`oauth`).
/// `invalid`: an unknown server or one that does not sign in.
pub async fn sign_out_mcp_server(server: String) -> Result<(), UiError> {
    run(|app| async move { app.sign_out_mcp_server(&server).await }).await
}

/// Pins a surface last on Home; returns its id.
pub async fn pin_surface(input: UiSurfaceInput) -> Result<String, UiError> {
    run(|app| async move { app.pin_surface(input).await }).await
}

/// Removes a surface from Home.
pub async fn unpin_surface(id: String) -> Result<(), UiError> {
    run(|app| async move { app.unpin_surface(&id).await }).await
}

/// Dismisses an Inbox notice.
pub async fn dismiss_notice(id: i64) -> Result<(), UiError> {
    run(|app| async move { app.dismiss_notice(id).await }).await
}

/// Retries a `RunFailed` notice's conversation, then dismisses the notice. Throws `invalid` for a
/// notice of another kind or a conversation that is busy or has nothing to retry.
pub async fn retry_notice(id: i64) -> Result<(), UiError> {
    run(|app| async move { app.retry_notice(id).await }).await
}

/// **Stop them** on a `TasksBlocked` notice: aborts every task blocked on a turned-off
/// extension, then dismisses the notice. Throws `invalid` for a notice of another kind.
pub async fn stop_blocked_tasks(id: i64) -> Result<(), UiError> {
    run(|app| async move { app.stop_blocked_tasks(id).await }).await
}

/// **Stop** in the composer or a run's dialog: aborts the work of conversation
/// `conversation_id` and no other (its extension runs end and their dialogs go), and discards
/// the runtime (as after a crash) if a turn has not ended within about 10 s. The stopped turn's
/// [`submit`] then returns [`UiSubmitStatus::Stopped`] (or, after a discard, throws). An idle
/// conversation is left as it is. `not_running` while PiDroid starts.
pub async fn stop_turn(conversation_id: String) -> Result<(), UiError> {
    run(|app| async move { app.stop_turn(&conversation_id).await.map(|_| ()) }).await
}

/// Retries conversation `conversation_id`'s failed run (`Last run failed: …`) and waits until it
/// is answered or parks. Throws `invalid` while it is busy, or with nothing to retry.
pub async fn retry_conversation(conversation_id: String) -> Result<(), UiError> {
    run(|app| async move { app.retry_conversation(&conversation_id).await }).await
}

/// Grants what a `CapabilityRequired` notice names (its `capability`: for `fs`, that path and
/// below) for `scope` and dismisses it.
pub async fn grant_from_notice(id: i64, scope: UiScope) -> Result<(), UiError> {
    run(|app| async move { app.grant_from_notice(id, scope.into()).await.map(|_| ()) }).await
}

/// What there is to page of the diff `of`. Throws `invalid` when the change was replaced.
pub async fn diff_summary(of: UiDiffOf) -> Result<UiDiffSummary, UiError> {
    run(move |app| async move { app.diff_summary(of).await }).await
}

/// A page of the files of diff `digest`, from number `from`; none past the end. Throws `invalid` when the change was
/// replaced.
pub async fn diff_files(
    of: UiDiffOf,
    digest: String,
    from: i64,
) -> Result<Vec<UiDiffFile>, UiError> {
    run(move |app| async move { app.diff_files(of, digest, from).await }).await
}

/// Compares again the files diff `digest` left out because PiDroid closed while comparing them (rows of kind
/// `closed`). Read the diff again afterwards. Throws `invalid` when the change was replaced.
pub async fn retry_diff(of: UiDiffOf, digest: String) -> Result<(), UiError> {
    run(move |app| async move { app.retry_diff(of, digest).await }).await
}

/// The rows of chunk `chunk` of diff `digest`; none past the end. Throws `invalid` when the change was replaced.
pub async fn diff_chunk(
    of: UiDiffOf,
    digest: String,
    chunk: i64,
) -> Result<Vec<UiDiffLine>, UiError> {
    run(move |app| async move { app.diff_chunk(of, digest, chunk).await }).await
}

/// Answers the source-change card `id` (Inbox): `install` records the approval and the install path installs it;
/// otherwise the change is dropped. Throws `invalid` with plain text for a card that was answered or replaced, or
/// when PiDroid's source changed since the card was made (the card is then gone).
pub async fn answer_source_proposal(id: String, install: bool) -> Result<(), UiError> {
    run(move |app| async move { app.answer_source_proposal(id, install).await }).await
}

/// The kept generations of PiDroid's own code, oldest first (Settings → PiDroid's own code). Read from the disk, so it
/// works while the agent is not running. The original code alone is always there and is not listed: it is
/// `set_js_generation(null)`, and is the active one while no listed generation is.
pub async fn js_generations() -> Result<Vec<UiJsGeneration>, UiError> {
    run(|app| async move { Ok(app.js_generations()) }).await
}

/// What version `id` of PiDroid's own code changes: its changes, newest first, and the whole version against the
/// release it is on. Read from the disk. Throws `invalid` with plain text for a version that is gone or whose source
/// cannot be read.
pub async fn js_version(id: i64) -> Result<UiJsVersion, UiError> {
    run(move |app| async move { app.js_version(id).await }).await
}

/// Version [id] of PiDroid's own code as a `git format-patch` file, staged like
/// [`export_markdown`]'s for the host's Share (`shareFile`). Errors: `invalid` (the version is
/// gone, or cannot be shared this way, such as one with a binary change).
pub async fn export_js_patch(id: i64) -> Result<UiExportFile, UiError> {
    run(move |app| async move { app.export_js_patch(id).await }).await
}

/// Makes generation `id` of PiDroid's own code the one that runs, or with `null` the original code alone (rolling every
/// edit back), once the agent is idle. Returns after the switch. Works while the agent is not running: the change
/// applies at the next start. Throws `invalid` for a generation that is gone or was set aside, and `failed` with the
/// reason when PiDroid cannot start with it (the code that ran before runs again).
pub async fn set_js_generation(id: Option<i64>) -> Result<(), UiError> {
    run(move |app| async move { app.set_js_generation(id).await }).await
}

/// Turns generation `id` on, set aside or not, once the agent is idle. A version made for an earlier PiDroid is checked
/// against this one first. Throws `invalid` for a generation that is gone or that an update replaced, and `failed` with
/// the reason when it does not work: the code that ran before keeps running. With the agent not running the change
/// applies at the next start.
pub async fn retry_js_generation(id: i64) -> Result<(), UiError> {
    run(move |app| async move { app.retry_js_generation(id).await }).await
}

/// Answers skill proposal `id` (the Inbox's skill card): `add` writes exactly the files on the
/// card to `/files/skills/<name>`, replacing the folder there, and turns the skill on; otherwise
/// it is dismissed. Throws `invalid` for a proposal no longer waiting, or when the files written
/// do not read back as the card's (`Changed while reviewing; review again`).
pub async fn answer_skill_proposal(id: String, add: bool) -> Result<(), UiError> {
    run(move |app| async move { app.answer_skill_proposal(id, add).await }).await
}

/// Makes `version` the active version of extension `name` (a rollback or an enable), or with
/// `None` turns it off. Throws `failed` with the reason when the version does not load.
pub async fn set_extension_active(name: String, version: Option<String>) -> Result<(), UiError> {
    run(move |app| async move { app.set_extension_active(name, version).await }).await
}

/// Deletes `version` of extension `name`, or with `None` every version of it.
pub async fn delete_extension(name: String, version: Option<String>) -> Result<(), UiError> {
    run(move |app| async move { app.delete_extension(name, version).await }).await
}

/// The installed extensions, each with its versions.
pub async fn extensions() -> Result<Vec<UiExtension>, UiError> {
    run(|app| async move { app.extensions().await }).await
}

/// The grants in force.
pub async fn grants() -> Result<Vec<UiGrant>, UiError> {
    run(|app| async move { app.grants().await }).await
}

/// Settings → Device access (P21): each release device source with an Android permission, in
/// declaration order. Static data: it needs no running core.
pub fn device_access() -> Vec<UiDeviceSource> {
    crate::device::decl::sources()
        .release()
        .filter_map(|s| {
            let p = s.android_permission.as_ref()?;
            Some(UiDeviceSource {
                path: s.path.clone(),
                title: s.title.clone(),
                permission: p.name.clone(),
                disclosure: p.disclosure.clone(),
            })
        })
        .collect()
}

/// Removes a grant.
pub async fn revoke_grant(id: i64) -> Result<(), UiError> {
    run(|app| async move { app.revoke_grant(id).await }).await
}

/// Removes every "This conversation" grant of conversation thread `thread` (its root id, a
/// grant's `conversation`), Settings' "Revoke all". Grants of other threads, and global ones,
/// stay. Throws `invalid` for a `thread` that is not a conversation id.
pub async fn revoke_thread_grants(thread: String) -> Result<(), UiError> {
    run(|app| async move { app.revoke_thread_grants(&thread).await }).await
}

/// The newest `limit` audit rows (clamped to 1..=1,000) older than row `before` (all if `None`),
/// newest first.
pub async fn activity(before: Option<i64>, limit: i32) -> Result<Vec<UiAudit>, UiError> {
    let limit = usize::try_from(limit.clamp(1, MAX_ACTIVITY)).unwrap_or(1);
    run(move |app| async move { app.activity(before, limit).await }).await
}

/// Today's model budget.
pub async fn budget() -> Result<UiBudget, UiError> {
    run(|app| async move { app.budget().await }).await
}

/// Sets the daily model limits (`None`: no limit). A negative value is `invalid`.
pub async fn set_budget_limits(requests: Option<i64>, bytes: Option<i64>) -> Result<(), UiError> {
    let limit = |v: Option<i64>| -> Result<Option<u64>, UiError> {
        v.map(|n| {
            u64::try_from(n)
                .map_err(|_| UiError::new("invalid", format!("invalid: a negative limit ({n})")))
        })
        .transpose()
    };
    let (requests, bytes) = (limit(requests)?, limit(bytes)?);
    run(move |app| async move { app.set_budget_limits(requests, bytes).await }).await
}

/// The sealed secrets' bindings (never their values).
pub async fn secrets() -> Result<Vec<UiSecret>, UiError> {
    run(|app| async move { app.secrets().await }).await
}

/// Removes a secret (never the provider key).
pub async fn remove_secret(name: String) -> Result<(), UiError> {
    run(|app| async move { app.remove_secret(&name).await }).await
}

/// The secrets built-ins and extensions declare (never their values).
pub async fn declared_secrets() -> Result<Vec<UiDeclaredSecret>, UiError> {
    run(|app| async move { app.declared_secrets().await }).await
}

/// Seals `value` as the declared secret `name`. `origins` are the destinations the page showed. Write-only: the
/// value is moved into `Zeroizing` as the call's first step and never returned or logged. `invalid`: nothing
/// declares `name`, the destinations differ, or the value is empty, over 8 KiB or not visible ASCII.
pub async fn set_declared_secret(
    name: String,
    value: String,
    origins: Vec<String>,
) -> Result<(), UiError> {
    run(|app| async move {
        let value = zeroize::Zeroizing::new(value);
        app.set_declared_secret(&name, &value, &origins).await
    })
    .await
}

/// The tool views (spec §7.6): the built-ins', embedded at build time, then every installed
/// extension version's (plan 2a Task 9). Read again on each `watch_extensions` change.
pub async fn tool_views() -> Result<Vec<UiToolView>, UiError> {
    run(|app| async move { Ok((*app.tool_views().await).clone()) }).await
}

/// Whether a copy of the conversations from before a PiDroid update exists: Settings →
/// Backup shows "Restore the copy from before the update" only then.
pub fn has_preupdate_copy() -> Result<bool, UiError> {
    Ok(attached()?.app.has_preupdate_copy())
}

/// Puts the copy from before the update back (the user confirmed in Settings → Backup):
/// PiDroid closes, restores the conversations as they were before the update, and starts
/// again; the status after. `invalid` when there is no copy.
pub async fn restore_preupdate_copy() -> Result<UiStatus, UiError> {
    run(|app| async move {
        let status = app.restore_preupdate_copy().await?;
        Ok(status_of(&app, &status))
    })
    .await
}

/// The user's standing instructions (`""` when none are set).
pub async fn instructions() -> Result<String, UiError> {
    run(|app| async move { app.instructions().await }).await
}

/// Replaces the user's standing instructions; over 32 KiB of UTF-8 is `invalid`.
pub async fn set_instructions(text: String) -> Result<(), UiError> {
    run(|app| async move { app.set_instructions(&text).await }).await
}

/// The skills for Settings → Skills (plan 2d): name, description and diagnostics are
/// untrusted plain text; the state and source texts are Rust's.
pub async fn skills() -> Result<Vec<UiSkill>, UiError> {
    run(|app| async move { app.skills().await }).await
}

/// The skills ([`skills`]), then each change.
pub fn watch_skills(sink: StreamSink<Vec<UiSkill>>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_skills();
    spawn_pump(rx, move |l| sink.add((*l).clone()).is_ok())
}

/// Skills found but not listed (nested too deep, a folder name PiDroid cannot use, no
/// description, past the discovery cap), each `<path>: <why>`, then each change. Untrusted
/// plain text.
pub fn watch_skill_problems(sink: StreamSink<Vec<String>>) -> Result<(), UiError> {
    let rx = attached()?.app.watch_skill_problems();
    spawn_pump(rx, move |l| sink.add((*l).clone()).is_ok())
}

/// Stages skill `key` (a [`UiSkill::key`] of yours, `user/<dir>`) as its files are now for
/// the review screen. `invalid`: no such skill, an extension's (not reviewed here yet), past a
/// cap (`Not a skill: <reason>`).
pub async fn review_skill(key: String) -> Result<UiSkillReview, UiError> {
    run(|app| async move { app.review_skill(&key).await }).await
}

/// Add from git (Settings → Skills): fetches the skill at `url`, `reference` (a branch, tag or
/// full commit id; empty for the default branch) and `folder` (empty for the top) and stages its
/// review. Nothing is written until [`approve_skill`]. `invalid`: the input, the fetch or the
/// files, as the user's text.
pub async fn add_skill_from_git(
    url: String,
    reference: String,
    folder: String,
) -> Result<UiSkillFetch, UiError> {
    run(|app| async move { app.add_skill_from_git(&url, &reference, &folder).await }).await
}

/// Check for update (`reference` none) or Change version of a skill added from git, staged for
/// review like [`add_skill_from_git`]; `up_to_date` when the files are the installed ones.
pub async fn update_skill_from_git(
    key: String,
    reference: Option<String>,
) -> Result<UiSkillFetch, UiError> {
    run(|app| async move { app.update_skill_from_git(&key, reference.as_deref()).await }).await
}

/// Turn on, from the review screen: records exactly the reviewed files and turns the skill
/// on; an imported skill's files are written first. `invalid`: `Changed while reviewing;
/// review again`, or a review that is no longer open.
pub async fn approve_skill(review_id: String) -> Result<(), UiError> {
    run(|app| async move { app.approve_skill(&review_id).await }).await
}

/// Turns skill `key` on or off. `invalid`: never reviewed, or not a key.
pub async fn set_skill_on(key: String, on: bool) -> Result<(), UiError> {
    run(|app| async move { app.set_skill_on(&key, on).await }).await
}

/// Deletes skill `key` (`user/<dir>` only): its folder and its review record. `invalid` for
/// an extension's skill, which goes away with its extension.
pub async fn delete_skill(key: String) -> Result<(), UiError> {
    run(|app| async move { app.delete_skill(&key).await }).await
}

/// Reads the file the host staged at `path` (the document picker's file, directly inside the
/// staging directory) as a single skill (`.zip`/`.skill`, at most 8 MiB: [`UiImport::skill`],
/// approved with [`approve_skill`]) or a Pi package (`.tgz`/`.zip`, at most 16 MiB:
/// [`UiImport::package`], imported with [`approve_package`]) and stages its review, in memory;
/// the staged file is removed either way. `invalid`: `Not a skill: <reason>`, `Not a skill or
/// Pi package: <reason>`, a package refusal (`The package is over …`, `This package has no
/// skills or prompts PiDroid can import.`), or not a staged file.
pub async fn import_skill(path: String) -> Result<UiImport, UiError> {
    run(|app| async move { app.import_skill(&path).await }).await
}

/// Import, from a package's review screen: writes its skills (reviewed and on) and prompts one
/// by one, never over a skill or prompt you have, and returns each item's result (an item
/// that fails keeps the ones written before it). `invalid`: a review that is no longer open.
pub async fn approve_package(review_id: String) -> Result<Vec<UiImportResult>, UiError> {
    run(|app| async move { app.approve_package(&review_id).await }).await
}

/// The MCP servers for Settings → MCP servers (plan 2e). Name, URL and description are the
/// user's; a token is never here, only `has_token`.
pub async fn mcp_servers() -> Result<Vec<UiMcpServer>, UiError> {
    run(|app| async move { app.mcp_servers().await }).await
}

/// The MCP servers ([`mcp_servers`]), then each change.
pub fn watch_mcp_servers(sink: StreamSink<Vec<UiMcpServer>>) -> Result<(), UiError> {
    let core = attached()?;
    let rx = core.app.watch_mcp_servers();
    // A first read publishes the stored list (with whether each token is stored).
    let app = core.app.clone();
    core.rt.spawn(async move {
        if let Err(e) = app.mcp_servers().await {
            log::warn!(target: "pidroid::ui", "reading the MCP servers: {e}");
        }
    });
    spawn_pump(rx, move |l| sink.add((*l).clone()).is_ok())
}

/// Adds (`original_name` unset) or edits an MCP server. `invalid` with the text to show (the
/// Copy table's save errors; the name cannot change). The token is moved into `Zeroizing` as
/// [`crate::app::App::save_mcp_server`]'s first step, as [`set_provider_key`] does, and never
/// returned.
pub async fn save_mcp_server(input: UiMcpServerInput) -> Result<(), UiError> {
    run(|app| async move { app.save_mcp_server(input).await }).await
}

/// Adds or edits the Anytype server (trusted UI only): [`crate::app::App::save_anytype_server`].
pub async fn save_anytype_server(input: UiAnytypeServerInput) -> Result<(), UiError> {
    run(|app| async move { app.save_anytype_server(input).await }).await
}

/// Deletes an MCP server with its token and its permissions. `invalid`: no such server.
pub async fn remove_mcp_server(name: String) -> Result<(), UiError> {
    run(|app| async move { app.remove_mcp_server(&name).await }).await
}

/// The server page's "Allow read-only tools without asking" (trusted UI only). `invalid`: no
/// such server, `Connect the server first.` when turning it on before its tools were read, or
/// `The server's tools changed; look again.` when `shown` (the page's [`UiMcpServer::shown`])
/// is not what Rust has observed since.
pub async fn set_mcp_read_only_auto(
    name: String,
    on: bool,
    shown: Option<String>,
) -> Result<(), UiError> {
    run(|app| async move {
        app.set_mcp_read_only_auto(&name, on, shown.as_deref())
            .await
    })
    .await
}

/// Connects to an MCP server again (the Anytype server: through its link, waiting for the
/// bridge's answer). `invalid`: no such server.
pub async fn reconnect_mcp_server(name: String) -> Result<(), UiError> {
    run(|app| async move { app.reconnect_mcp_server(&name).await }).await
}

/// The installed Anytype bridge apps, by package (the add sheet's picker).
pub async fn anytype_find() -> Result<UiAnytypeFind, UiError> {
    run(|app| async move { Ok(app.anytype_find().await) }).await
}

/// Anytype's approval screen returned with `ok`; Rust connects to check either way.
/// `invalid`: `server` is not the Anytype server.
pub async fn anytype_approval_done(server: String, ok: bool) -> Result<(), UiError> {
    run(|app| async move { app.anytype_approval_done(&server, ok).await }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppError, AppStatus};
    use crate::broker::BrokerError;
    use crate::surfaces::SurfaceError;
    use tokio::sync::watch;

    /// A panic in a call is a `failed` UiError, not a panic out of the API.
    #[test]
    fn panic_is_failed() {
        let r: Result<(), UiError> = futures::executor::block_on(caught(async {
            panic!("boom");
        }));
        assert_eq!(r.unwrap_err().code, "failed");
        let ok = futures::executor::block_on(caught(async { Ok::<_, AppError>(7) }));
        assert_eq!(ok, Ok(7));
    }

    /// P19: a failed run after admission is `Failed` with its reason; a refusal stays an error.
    #[test]
    fn submit_result_failed_only_after_admission() {
        use crate::agent::AgentError;
        use crate::runtime::RuntimeError;
        let js = |m: &str| {
            Err(AppError::Agent(AgentError::Runtime(RuntimeError::Js(
                m.into(),
            ))))
        };
        assert_eq!(
            submit_result(js("Error: Unanswered: model_error: 500")).unwrap(),
            UiSubmitResult {
                status: UiSubmitStatus::Failed,
                error: Some("model_error: 500".into())
            }
        );
        // Stop: a calm `Stopped`, not a failure.
        for stopped in [
            "Error: Unanswered: aborted",
            "Error: Unanswered: aborted: by the user",
        ] {
            assert_eq!(
                submit_result(js(stopped)).unwrap(),
                UiSubmitResult {
                    status: UiSubmitStatus::Stopped,
                    error: None
                }
            );
        }
        assert_eq!(
            submit_result(js("Error: Unanswered: aborted_by_budget"))
                .unwrap()
                .status,
            UiSubmitStatus::Failed
        );
        assert!(submit_result(js("Error: Busy: the conversation is busy")).is_err());
        assert!(submit_result(Err(AppError::NotRunning(AppStatus::Paused))).is_err());
        // The stored message's turn is recovered and still running: nothing failed.
        assert_eq!(
            submit_result(Ok(SubmitOutcome::Interrupted)).unwrap(),
            UiSubmitResult {
                status: UiSubmitStatus::Parked,
                error: None
            }
        );
        assert_eq!(
            submit_result(Ok(SubmitOutcome::Parked)).unwrap(),
            UiSubmitResult {
                status: UiSubmitStatus::Parked,
                error: None
            }
        );
    }

    /// Plan 2d Task 4: Rust's refusal of a composer skill is shown to the user as it is.
    #[test]
    fn skill_refusals_map_to_codes() {
        let not_on = UiError::from(AppError::Agent(AgentError::Skills(SkillsError::NotOn(
            "notes".into(),
        ))));
        assert_eq!(
            not_on,
            UiError::new("invalid", "NotFound: no skill named notes is on")
        );
        let big = UiError::from(AppError::Agent(AgentError::Skills(
            SkillsError::InvokeTooLarge {
                name: "notes".into(),
                bytes: 131_073,
            },
        )));
        assert_eq!(
            big,
            UiError::new(
                "limit",
                "LimitExceeded: skill notes is 131073 bytes; at most 131072 can be used from the composer. Ask the agent to read it instead."
            )
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pump_sends_current_then_changes_and_stops() {
        let (tx, rx) = watch::channel(1);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let got = seen.clone();
        let task = tokio::spawn(pump(rx, move |v| {
            let mut got = got.lock().unwrap();
            got.push(v);
            got.len() < 3
        }));
        tokio::task::yield_now().await;
        assert_eq!(
            seen.lock().unwrap().first(),
            Some(&1),
            "the current value first"
        );
        for v in 2..=10 {
            tx.send_replace(v);
            tokio::task::yield_now().await;
        }
        task.await.unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "the pump stops when send fails: {seen:?}");
        assert!(seen.windows(2).all(|w| w[0] < w[1]), "in order: {seen:?}");
    }

    fn code(e: AppError) -> (String, String) {
        let e = UiError::from(e);
        (e.code, e.message)
    }

    #[test]
    fn ui_api_errors() {
        assert_eq!(
            code(AppError::NotRunning(AppStatus::Paused)),
            (
                "not_running".into(),
                "PiDroid is not running (paused)".into()
            )
        );
        assert_eq!(
            code(AppError::Broker(BrokerError::AlreadyAnswered("a1".into()))).0,
            "already_answered"
        );
        assert_eq!(code(AppError::Invalid("x".into())).0, "invalid");
        // The broker's sentence reaches the card as it is, without the log prefix.
        let thread_less = "this card is not part of a conversation: allow it once \
                           or always.";
        assert_eq!(
            code(AppError::Broker(BrokerError::InvalidGrant(
                thread_less.into()
            ))),
            ("invalid".into(), thread_less.into())
        );
        assert_eq!(
            code(AppError::Io("saving the instructions: EACCES".into())),
            (
                "failed".into(),
                "PiDroid could not read or save this setting. Try again.".into()
            )
        );
        assert_eq!(
            code(AppError::ProviderKey(
                "\"prov-a\" is the provider key".into()
            ))
            .0,
            "provider_key"
        );
        assert_eq!(
            code(AppError::Surface(SurfaceError::Invalid("x".into()))).0,
            "invalid"
        );
        assert_eq!(
            code(AppError::Surface(SurfaceError::NotFound("srf_1".into()))).0,
            "invalid"
        );
        assert_eq!(
            code(AppError::Agent(AgentError::CannotWait("Too many."))),
            ("limit".to_owned(), "Too many.".to_owned())
        );
        assert_eq!(code(AppError::Surface(SurfaceError::Full)).0, "limit");
        assert_eq!(
            code(AppError::Refused("net:https://a.example".into())),
            ("refused".into(), "net:https://a.example".into())
        );
        assert_eq!(
            code(AppError::Failed(
                "No app on this device can open tel: links.".into()
            )),
            (
                "failed".into(),
                "No app on this device can open tel: links.".into()
            )
        );
        let other = AppError::Broker(BrokerError::UnknownApproval("a2".into()));
        let shown = other.to_string();
        assert_eq!(code(other), ("failed".into(), shown));
        // The user's text, not the log's.
        assert_eq!(
            code(AppError::Export(crate::export::ExportError::BadPassphrase)),
            ("failed".into(), "The passphrase is wrong.".into())
        );
    }

    #[test]
    fn frb_async_runs_on_the_core_runtime() {
        let core = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("pidroid-tokio")
            .build()
            .unwrap();
        let name = || async { std::thread::current().name().map(str::to_owned) };
        let on_core = spawn_on(Some(core.handle()), name());
        assert_eq!(
            core.block_on(on_core).unwrap().as_deref(),
            Some("pidroid-tokio")
        );
        // No core attached (no test attaches one): the fallback runtime, and the call reports
        // `not_running` from there.
        let fallback = CoreAsyncRuntime.spawn(async move { (name().await, ui_status().is_err()) });
        let (thread, refused) = core.block_on(fallback).unwrap();
        assert_eq!(thread.as_deref(), Some("pidroid-frb-fallback"));
        assert!(refused);
    }

    #[test]
    fn ui_status_reports_init_failure() {
        // No test attaches a core, so every call reports why there is none.
        let e = ui_status().unwrap_err();
        assert_eq!(e.code, "not_running");
        set_init_failure("keys/secret.key: unwrap failed".into());
        let e = ui_status().unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            (
                "not_running",
                "PiDroid's core did not start: keys/secret.key: unwrap failed"
            )
        );
    }
}
