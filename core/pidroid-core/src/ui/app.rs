//! Home (spec §7.4): the pinned surfaces, read before the agent starts, and the trusted
//! pin/unpin. The conversation feed: what the runtime pushes ([`crate::ui::conversation`]),
//! merged and published for the UI, and the UI's composer.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::watch;

use crate::agent::{Agent, AgentError, SubmitOutcome, WakeState};
use crate::app::UI_OPEN_PREFIX;
use crate::app::{model_unavailable, unavailable_model};
use crate::app::{App, AppError, AppStatus, McpKeys, ReviewCards};
use crate::broker::capability::card_unsafe;
use crate::broker::capability::Mode;
use crate::broker::Request;
use crate::broker::{ApprovalAnswer, ApprovalId, GateVerdict, GrantScope, NoticeGrant};
use crate::datadir::{read_instructions, write_instructions, MAX_INSTRUCTIONS_BYTES};
use crate::egress::SecretBinding;
use crate::ext::install::download;
use crate::ext::review::Extensions;
use crate::ext::{ExtError, ExtensionVersion, ProposalCard};
use crate::gateway::{budget_line, BudgetLimits, BudgetStatus, ModelBudget};
use crate::jsbuild::proposal_store::REVIEW_KIND as SOURCE_KIND;
use crate::media::{MediaError, MediaKind};
use crate::models::{check_choice, AgentChoice};
use crate::policy::NoticeKind;
use crate::providers::is_provider_secret;
use crate::review::{Review, State};
use crate::runtime::RuntimeError;
use crate::skills::SkillKey;
use crate::surfaces::read_home;
use crate::ui::api::types::{
    UiApproval, UiAsk, UiAudit, UiBudget, UiBugReportFile, UiCommand, UiConversation,
    UiConversationMatches, UiConversationMeta, UiConversationSearch, UiDeclaredSecret, UiDraft,
    UiDraftAttachment, UiEntryText, UiExportFile, UiExtension, UiExtensionVersion, UiGrant,
    UiImport, UiImportResult, UiInbox, UiLive, UiMedia, UiModel, UiOpenLink, UiRendererMessage,
    UiReturnedSend, UiReview, UiRunNotice, UiSecret, UiSkill, UiSkillFetch, UiSkillReview, UiSlots,
    UiSurface, UiSurfaceInput, UiTemplate, UiToolView,
};
use crate::ui::attachments;
use crate::ui::conversation::{
    live_from, valid_conversation_id, visible_conversation_id, ConvHolder, UiPush, EARLIER_PAGE,
    MAX_TITLE_BYTES,
};
use crate::ui::export_bug;
use crate::ui::export_md::{self, export_file_name, MAX_EXPORT_BYTES};
use crate::ui::inbox::approval_whole_text;
use crate::ui::inbox::{
    alerts, approval_view, carried_tip, grant_view, notice_conversation, notice_view,
    review_alerts, say_changed,
};
use crate::ui_runs::{RunRequest, MAX_COMMAND_ARGS, NO_COMMAND};
use crate::ui_slots::SlotName;
use crate::vfs::path::check_folder;
use crate::waker::Alert;

/// Most audit rows [`App::activity`] returns.
pub const MAX_ACTIVITY: usize = 1_000;

const LOG: &str = "pidroid::ui";
/// The picker's badge on a custom provider's models (Copy, Picker).
const CUSTOM_BADGE: &str = "Custom";
/// The picker's badge on an extension provider's models: its name comes from the extension, so
/// the badge keeps it from passing for a built-in's.
const EXTENSION_BADGE: &str = "Extension";

/// The picker's badge for `provider`: `Custom`, `Extension`, or none for a built-in.
fn provider_badge(reg: &crate::providers::registry::Registry, provider: &str) -> Option<String> {
    if reg.custom(provider).is_some() {
        Some(CUSTOM_BADGE.to_owned())
    } else if reg.ext(provider).is_some() {
        Some(EXTENSION_BADGE.to_owned())
    } else {
        None
    }
}

/// `url` as the URL parser writes it, if it is an `http(s)` URL: people and Markdown write
/// `https://a.example`, and `/device/open` takes `https://a.example/`. A string the card could
/// not show as it is (card-unsafe characters, surrounding spaces) is left for the request to
/// refuse, since parsing would encode or drop them.
fn normal_form(url: &str) -> Cow<'_, str> {
    if url.chars().any(card_unsafe) || url.trim() != url {
        return url.into();
    }
    match url::Url::parse(url) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => String::from(parsed).into(),
        _ => url.into(),
    }
}

/// The refusal for an id no kept generation has.
fn gone() -> AppError {
    AppError::Invalid(crate::jsbuild::InstallError::Gone.to_string())
}

/// A switch of PiDroid's own code that did not happen, as the UI takes it.
fn switch_error(e: crate::jsbuild::InstallError) -> AppError {
    use crate::jsbuild::InstallError;
    match e {
        InstallError::Gone | InstallError::Parked | InstallError::Replaced => {
            AppError::Invalid(e.to_string())
        }
        e => AppError::Failed(e.to_string()),
    }
}

/// A set-aside reason as Settings shows it: what did not start needs no saying where the cause follows.
fn shown_reason(reason: String) -> String {
    match reason.strip_prefix("it did not start: ") {
        Some(cause) if !cause.is_empty() => cause.to_string(),
        _ => reason,
    }
}

/// The most characters of a change's message the details screen shows.
const MAX_MESSAGE_CHARS: usize = 4_000;

fn version_view(v: crate::jsbuild::history::VersionDetail) -> crate::ui::api::types::UiJsVersion {
    use crate::ext::proposal::clean;
    use crate::jsbuild::history::{FileChange, FileStat, Moved};
    use crate::ui::api::types::{UiJsChange, UiJsFile, UiJsVersion};
    let files = |files: Vec<FileStat>| -> Vec<UiJsFile> {
        files
            .into_iter()
            .map(|f| UiJsFile {
                shown: clean(&f.path),
                run: f.path.starts_with("runtime-js/src/"),
                change: match f.change {
                    FileChange::Added => "added",
                    FileChange::Changed => "changed",
                    FileChange::Deleted => "deleted",
                    FileChange::Executable => "executable",
                    FileChange::NotExecutable => "not_executable",
                    FileChange::Symlink => "symlink",
                    FileChange::File => "file",
                    FileChange::Submodule => "submodule",
                }
                .into(),
                added: to_i64(f.added),
                removed: to_i64(f.removed),
                binary: f.binary,
                path: f.path,
            })
            .collect()
    };
    let text = |s: &str| {
        let cut: String = s.chars().take(MAX_MESSAGE_CHARS).collect();
        let mut out = cut.lines().map(clean).collect::<Vec<_>>().join("\n");
        if cut.len() < s.len() {
            out.push('…');
        }
        out
    };
    UiJsVersion {
        release: clean(&v.release),
        changes: v
            .changes
            .into_iter()
            .map(|c| UiJsChange {
                subject: text(&c.subject),
                message: text(&c.message),
                time_ms: to_i64(c.time_ms),
                moved: match c.moved {
                    Moved::No => "none",
                    Moved::Same => "same",
                    Moved::Changed => "changed",
                    Moved::Dropped => "dropped",
                    Moved::Unreadable => "unreadable",
                }
                .into(),
                files: files(c.files),
                approved_files: files(c.approved_files),
                differing_files: c.differing_files,
                commit: c.commit,
                approved: c.approved,
            })
            .collect(),
        files: files(v.files),
    }
}

/// What Settings says of a version an update replaced, from the reason it was set aside with.
fn replaced_line(reason: &str) -> Option<String> {
    use crate::jsbuild::Replaced;
    Some(match crate::jsbuild::replaced_by(reason)? {
        Replaced::CarriedInto(id) => format!("Carried forward into version {id}"),
        Replaced::PartOfPiDroid => "All of its changes are now part of PiDroid".into(),
        Replaced::CarriedOutsideCode => {
            "Its changes were carried over; none of them is to PiDroid's own code".into()
        }
    })
}

/// A withdrawn send as the runtime reports it (`withdrawnSends`).
#[derive(serde::Deserialize)]
struct WithdrawnSend {
    id: String,
    text: String,
    attachments: Vec<String>,
    #[serde(default)]
    skill: Option<String>,
    #[serde(default)]
    template: Option<String>,
}

/// The draft entry for attachment `path`: its name is the path's last part, and the composer needs no type beyond it.
fn draft_attachment(path: &str) -> UiDraftAttachment {
    UiDraftAttachment {
        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        vfs_path: path.to_owned(),
        mime: String::new(),
    }
}

/// Keeps dialog `id` on screen while the runtime takes its answer, whatever else re-reads the slots or the Inbox
/// meanwhile, so that a refused answer leaves what the user typed. Dropped once the outcome is known, which the watchers
/// are then told.
struct Answering<'a> {
    app: &'a App,
    agent: &'a Agent,
    /// `None` when another answer to the dialog holds it already.
    id: Option<&'a str>,
}

impl<'a> Answering<'a> {
    fn new(app: &'a App, agent: &'a Agent, id: &'a str) -> Self {
        let mut ids = app.answering.lock().unwrap_or_else(|e| e.into_inner());
        let id = ids.insert(id.to_owned()).then_some(id);
        Self { app, agent, id }
    }
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        let Some(id) = self.id else { return };
        let mut ids = self.app.answering.lock().unwrap_or_else(|e| e.into_inner());
        ids.remove(id);
        drop(ids);
        self.agent.broker().runs().inputs_changed();
    }
}

impl App {
    /// The tool views (spec §7.6): the built-ins' ([`crate::a2ui::tool_views`], from the running build
    /// [`crate::jsbuild::Derived`]), then, while the agent runs, every installed version's, active
    /// or not ([`crate::a2ui::installed_tool_views`]), each keyed by its extension and version,
    /// so a row stamped with a version takes that version's view. Reread only when the
    /// extension store changed. The built-ins' alone when the agent does not run or the store
    /// cannot be read; every boot publishes [`App::watch_extensions`] again, so a page that
    /// read them while the agent was down reads the full list once it runs.
    pub async fn tool_views(&self) -> Arc<Vec<UiToolView>> {
        let builtins = crate::a2ui::tool_views();
        let slot = self.agent.read().await;
        let Some(agent) = slot
            .as_ref()
            .filter(|_| self.status() == AppStatus::Running)
        else {
            return builtins;
        };
        let store = agent.extensions().clone();
        let key = (Arc::as_ptr(&store) as usize, store.generation());
        if let Some((ptr, generation, views)) = self
            .tool_views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if (*ptr, *generation) == key {
                return views.clone();
            }
        }
        let read = tokio::task::spawn_blocking(move || store.versions().map_err(|e| e.to_string()))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let versions = match read {
            Ok(v) => v,
            Err(e) => {
                log::error!(target: LOG, "reading the installed extensions' views: {e}");
                return builtins;
            }
        };
        let mut views = (*builtins).clone();
        views.extend(crate::a2ui::installed_tool_views(&versions));
        let views = Arc::new(views);
        *self.tool_views.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((key.0, key.1, views.clone()));
        views
    }

    /// Home: the pinned surfaces in order. [`App::start`] loads it before any boot; every pin,
    /// unpin and data update publishes it again.
    pub fn watch_home(&self) -> watch::Receiver<Arc<Vec<UiSurface>>> {
        self.home.subscribe()
    }

    /// Pins `s` last on Home (its conversation id must be a conversation id; the rest checked by [`crate::surfaces::SurfaceStore::pin`]) and returns
    /// its id. Needs a running agent, which owns the store.
    pub async fn pin_surface(&self, s: UiSurfaceInput) -> Result<String, AppError> {
        // A pin always names its conversation: its actions go there, never to the one shown.
        if !valid_conversation_id(&s.conversation_id) {
            return Err(crate::surfaces::SurfaceError::Invalid(format!(
                "conversation id {:?} is not a conversation id",
                s.conversation_id.chars().take(64).collect::<String>()
            ))
            .into());
        }
        let now = self.cfg.agent.clock.now_ms();
        let id = {
            let slot = self.slot().await;
            self.running(&slot)?.surfaces().pin(&s.into(), now)?
        };
        self.reload_home();
        Ok(id)
    }

    /// Removes surface `id` from Home. Needs a running agent.
    pub async fn unpin_surface(&self, id: &str) -> Result<(), AppError> {
        {
            let slot = self.slot().await;
            self.running(&slot)?.surfaces().unpin(id)?;
        }
        self.reload_home();
        Ok(())
    }

    /// Reads Home from `<data>/db` (no `DataDir`: it may run before the agent starts) and
    /// publishes it, one reload at a time. A failing read (another version, say) logs and publishes an empty Home;
    /// the agent's start then fails with the same error.
    pub(crate) fn reload_home(&self) {
        let _one = self.home_lock.lock().unwrap_or_else(|e| e.into_inner());
        let home = match read_home(&self.cfg.agent.data_dir.join("db")) {
            Ok(rows) => rows.into_iter().map(UiSurface::from).collect(),
            Err(e) => {
                log::error!(target: LOG, "reading Home: {e}");
                vec![]
            }
        };
        self.home.send_replace(Arc::new(home));
        self.slots_tick.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// What conversation `conversation_id` shows in each UI slot, and the custom input it shows
    /// ([`crate::ui_runs::read_custom_input`]): `send` gets the state now,
    /// then the state after each change. Read from `<data>/db` like Home, so it works while
    /// the agent is closed or suspended. Sends are at most [`SLOTS_PUSH_INTERVAL`] apart; a
    /// change inside the interval waits for its end, so the newest state always arrives.
    /// The task `rt` runs ends when `send` returns `false` (the consumer is gone), which
    /// it learns at the next change, since it sends on every change, even to an unchanged state.
    pub fn watch_ui_slots(
        &self,
        conversation_id: &str,
        rt: &tokio::runtime::Handle,
        mut send: impl FnMut(Arc<UiSlots>) -> bool + Send + 'static,
    ) -> Result<(), AppError> {
        if !crate::ui::conversation::valid_conversation_id(conversation_id) {
            return Err(AppError::Invalid(format!(
                "conversation id {:?} is not a conversation id",
                conversation_id.chars().take(64).collect::<String>()
            )));
        }
        // Subscribed before the first read: a change in between is not missed.
        let mut tick = self.slots_tick.subscribe();
        let (app, conversation) = (self.me.clone(), conversation_id.to_owned());
        rt.spawn(async move {
            let mut first = true;
            loop {
                if !first && tick.changed().await.is_err() {
                    return;
                }
                first = false;
                let Some(a) = app.upgrade() else { return };
                let conv = conversation.clone();
                let Ok(slots) = tokio::task::spawn_blocking(move || a.read_ui_slots(&conv)).await
                else {
                    return;
                };
                if !send(slots) {
                    return;
                }
                tokio::time::sleep(SLOTS_PUSH_INTERVAL).await;
            }
        });
        Ok(())
    }

    /// Test-only: how many [`App::watch_ui_slots`] tasks run.
    #[cfg(feature = "test-hooks")]
    pub fn debug_slots_watchers(&self) -> usize {
        self.slots_tick.receiver_count()
    }

    /// The extensions in load order: the running agent's, else the order it last had.
    fn ext_order(&self) -> Vec<String> {
        let mut order = self.slot_order.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(agent) = self
            .agent
            .try_read()
            .ok()
            .and_then(|g| g.as_ref().map(|a| a.ext_load_order()))
            // Partial while a runtime loads its extensions.
            .filter(|_| !self.cfg.agent.ext_commands.is_booting())
        {
            *order = agent;
        } else {
            // No booted runtime to ask: the one that last booted may not have been read yet.
            for ext in self.cfg.agent.ext_commands.load_order() {
                if !order.contains(&ext) {
                    order.push(ext);
                }
            }
        }
        order.clone()
    }

    /// The commands the extensions registered, as the composer's `/` sheet lists them
    /// ([`crate::ui_runs::ExtCommands::list`]): those a runtime last reported, also while the
    /// agent is suspended or has not booted yet.
    pub fn commands(&self) -> Vec<UiCommand> {
        self.cfg.agent.ext_commands.list(&self.ext_order())
    }

    /// Runs listed command `id` (a [`UiCommand::id`]) in conversation `conversation`, with
    /// `args` the text typed after it (spec §5.6): starts a command run of the extension the
    /// list names ([`crate::agent::Agent::run_extension`]) and returns once it has started. A
    /// suspended agent is reopened first ([`App::slot`]). A command the list does not hold is
    /// [`AppError::Invalid`], and so are args over [`MAX_COMMAND_ARGS`] bytes.
    pub async fn run_command(
        &self,
        conversation: &str,
        id: &str,
        args: &str,
    ) -> Result<(), AppError> {
        if args.len() > MAX_COMMAND_ARGS {
            return Err(AppError::Invalid(format!(
                "a command's text is at most {MAX_COMMAND_ARGS} bytes"
            )));
        }
        let guard = self.slot().await;
        let agent = self.running(&guard)?;
        let (ext, command) = self
            .cfg
            .agent
            .ext_commands
            .find(id, &self.ext_order())
            .ok_or_else(|| AppError::Invalid(NO_COMMAND.into()))?;
        self.show_latest_of(conversation);
        let request = RunRequest::Command {
            ext,
            command,
            args: args.to_owned(),
        };
        agent
            .run_extension(conversation, request)
            .await
            .map_err(not_found)?;
        Ok(())
    }

    /// Reads what `conversation` shows in each slot, its custom input and its live runs. A failing
    /// read (another version, say) logs and shows nothing. The load order comes from the running
    /// agent, else the last one it reported.
    fn read_ui_slots(&self, conversation: &str) -> Arc<UiSlots> {
        let order = self.ext_order();
        let entries =
            crate::ui_slots::read_slots(&self.cfg.agent.data_dir.join("db"), conversation, &order)
                .unwrap_or_else(|e| {
                    log::error!(target: LOG, "reading UI slots: {e}");
                    vec![]
                });
        let policy_db = self.cfg.agent.data_dir.join("policy").join("policy.db");
        let custom = crate::ui_runs::read_custom_input_answering(
            &policy_db,
            conversation,
            &self.answering(),
        )
        .unwrap_or_else(|e| {
            log::error!(target: LOG, "reading the custom input: {e}");
            None
        });
        let runs = crate::ui_runs::read_live_runs(&policy_db, conversation).unwrap_or_else(|e| {
            log::error!(target: LOG, "reading the live runs: {e}");
            vec![]
        });
        let asking =
            crate::ui_runs::read_asking_tasks(&policy_db, conversation).unwrap_or_else(|e| {
                log::error!(target: LOG, "reading the asking tool calls: {e}");
                vec![]
            });
        Arc::new(UiSlots::from_entries(
            conversation,
            entries,
            custom,
            runs,
            asking,
        ))
    }

    /// [`App::answering`] as it is now.
    fn answering(&self) -> BTreeSet<String> {
        let ids = self.answering.lock().unwrap_or_else(|e| e.into_inner());
        ids.clone()
    }

    /// Test-only: sets (or, with `entry` `None`, clears) a slot entry through the running
    /// agent's store.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_slot_set(
        &self,
        slot: crate::ui_slots::SlotName,
        ext: &str,
        key: &str,
        conversation: Option<&str>,
        entry: Option<crate::ui_slots::SlotSurfaceIn>,
    ) -> Result<(), AppError> {
        let now = self.cfg.agent.clock.now_ms();
        let slot_guard = self.slot().await;
        self.running(&slot_guard)?.surfaces().slot_set(
            slot,
            ext,
            key,
            conversation,
            entry,
            0,
            now,
        )?;
        Ok(())
    }
}

/// The shortest time between two pushes of [`App::watch_ui_slots`].
pub const SLOTS_PUSH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// The conversation feed of an [`App`]: the held entries of the conversation shown, the
/// conversation list and what the UI watches. One per process; it outlives agent restarts.
pub(crate) struct ConvFeed {
    state: Mutex<FeedState>,
    conversation: watch::Sender<Arc<UiConversation>>,
    live: watch::Sender<Arc<UiLive>>,
    conversations: watch::Sender<Arc<Vec<UiConversationMeta>>>,
    /// The generation of the newest [`ConvFeed::forward`]: only its task may reset `live`.
    generation: AtomicU64,
}

/// What [`ConvFeed`] holds behind its lock.
#[derive(Default)]
struct FeedState {
    holder: ConvHolder,
    /// The conversation of the latest accepted push: the one the held entries belong to.
    shown: Option<String>,
    /// The conversation [`App::open_conversation`] asked for last: pushes of any other are
    /// dropped (Review Focus 5), also after its first push arrived, since a push the runtime
    /// sent before the switch can still land after it. `None` (before any open, and for each
    /// new agent, whose runtime picks the conversation at boot): every push is taken.
    selected: Option<String>,
    /// The item whose whole text is being read ([`App::entry_text`]).
    reading: Option<Reading>,
}

/// Where the text of item `key` is stored, as found for its first piece: the pieces after it
/// read the same entries, also once the item has left what is shown.
#[derive(Clone)]
struct Reading {
    key: String,
    conversation: String,
    entry_ids: Vec<String>,
    call_id: Option<String>,
}

/// What [`ConvFeed::request`] replaced.
struct Replaced {
    holder: ConvHolder,
    shown: Option<String>,
    selected: Option<String>,
    live: Arc<UiLive>,
}

impl FeedState {
    /// The conversation the UI shows: the one asked for, else the one pushed last.
    fn target(&self) -> Option<&String> {
        self.selected.as_ref().or(self.shown.as_ref())
    }

    /// A switch is under way: no push of the conversation asked for arrived yet.
    fn switching(&self) -> bool {
        self.selected.is_some() && self.selected != self.shown
    }

    /// Conversation `id` is the one held, and no switch to another is under way.
    fn shows(&self, id: &str) -> bool {
        !self.switching() && self.shown.as_deref() == Some(id)
    }

    fn snapshot(&self) -> UiConversation {
        UiConversation {
            conversation_id: self.target().cloned().unwrap_or_default(),
            ..self.holder.snapshot()
        }
    }
}

impl Default for ConvFeed {
    fn default() -> Self {
        Self {
            state: Mutex::new(FeedState::default()),
            conversation: watch::Sender::new(Arc::new(UiConversation::default())),
            live: watch::Sender::new(Arc::new(UiLive::default())),
            conversations: watch::Sender::new(Arc::new(Vec::new())),
            generation: AtomicU64::new(0),
        }
    }
}

impl ConvFeed {
    /// The generation for the next [`ConvFeed::forward`]: one more than any before.
    pub(crate) fn next_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst) + 1
    }

    /// Spawns the task that forwards a booted agent's pushes ([`crate::agent::Agent::ui_window`])
    /// into the holder, as forward `generation` (newer than any before it). `selected` is the
    /// conversation the agent's runtime booted on (the one the UI showed, when it still
    /// exists): only its pushes are taken. The task ends when the agent is gone; it then clears
    /// the live state, but for the model, only while no newer forward started (an old agent's end
    /// must not blank a new agent's run).
    pub(crate) fn forward(
        self: &Arc<Self>,
        mut rx: watch::Receiver<Option<Arc<UiPush>>>,
        generation: u64,
        selected: Option<String>,
    ) {
        self.generation.fetch_max(generation, Ordering::SeqCst);
        {
            let mut st = self.lock();
            // A model kept from the agent before is of the conversation shown.
            if selected.is_some() && selected != st.shown {
                self.live.send_replace(Arc::new(UiLive::default()));
            }
            st.selected = selected;
        }
        let feed = self.clone();
        tokio::spawn(async move {
            loop {
                let push = rx.borrow_and_update().clone();
                if let Some(push) = push {
                    feed.apply(&push);
                }
                if rx.changed().await.is_err() {
                    // The agent is gone: no run, streamed text or slot outlives it.
                    if feed.generation.load(Ordering::SeqCst) == generation {
                        // One step, so a switch's reset never brings the model back.
                        feed.live.send_modify(|live| {
                            *live = Arc::new(UiLive {
                                agent: live.agent.clone(),
                                ..UiLive::default()
                            });
                        });
                    }
                    return;
                }
            }
        });
    }

    /// Spawns the task that forwards a booted agent's conversation list
    /// ([`crate::agent::Agent::watch_conversations`]). Each row's `waiting` is read from the
    /// policy database at `policy_db` ([`crate::ui_runs::read_waiting_conversations`]) and
    /// re-read whenever `run_inputs` ticks, so the list follows a dialog being shown, answered
    /// or dropped. The list stays when the agent is gone.
    pub(crate) fn forward_list(
        self: &Arc<Self>,
        mut rx: watch::Receiver<Option<Arc<Vec<UiConversationMeta>>>>,
        mut run_inputs: watch::Receiver<u64>,
        policy_db: std::path::PathBuf,
    ) {
        let feed = self.clone();
        tokio::spawn(async move {
            // What the agent reported last; the list held before it reports is kept.
            let mut reported: Vec<UiConversationMeta> = feed.conversations.borrow().to_vec();
            loop {
                if let Some(list) = rx.borrow_and_update().clone() {
                    reported = list.to_vec();
                }
                run_inputs.borrow_and_update();
                let waiting = crate::ui_runs::read_waiting_conversations(&policy_db)
                    .unwrap_or_else(|e| {
                        log::error!(target: LOG, "reading the waiting conversations: {e}");
                        Default::default()
                    });
                let rows: Vec<UiConversationMeta> = reported
                    .iter()
                    .map(|r| UiConversationMeta {
                        waiting: waiting.contains(&r.id),
                        ..r.clone()
                    })
                    .collect();
                feed.conversations.send_if_modified(|held| {
                    let same = held.as_slice() == rows.as_slice();
                    if !same {
                        *held = Arc::new(rows);
                    }
                    !same
                });
                tokio::select! {
                    r = rx.changed() => if r.is_err() { return },
                    r = run_inputs.changed() => if r.is_err() { return },
                }
            }
        });
    }

    /// Applies `push`: dropped when another conversation is selected; a push of another
    /// conversation than the one held replaces the held entries; its window is merged
    /// (publishing the conversation when it changed) and its live state published.
    pub(crate) fn apply(&self, push: &UiPush) {
        let mut st = self.lock();
        if st
            .selected
            .as_ref()
            .is_some_and(|sel| *sel != push.conversation_id)
        {
            return;
        }
        let mut changed = false;
        if st.shown.as_deref() != Some(push.conversation_id.as_str()) {
            st.holder.clear();
            st.shown = Some(push.conversation_id.clone());
            changed = true;
        }
        changed |= st.holder.remove(&push.stale);
        if let Some(entries) = &push.entries {
            // A live-only push carries the last window on: it is not merged again.
            if !st
                .holder
                .last_window()
                .is_some_and(|m| Arc::ptr_eq(m, entries))
            {
                changed |= st.holder.merge_window(push.before.clone(), entries.clone());
            }
        }
        if changed {
            self.conversation.send_replace(Arc::new(st.snapshot()));
        }
        // Under the lock, so a stale push's live state never lands after a switch.
        let mut live = live_from(push.live.clone());
        live.failure = st.holder.shown_failure(live.failure);
        self.live.send_replace(Arc::new(live));
    }

    /// Applies the newest push of `rx`, if any, for a caller beside the forwarding task. The
    /// borrow is held meanwhile, so no newer push is published: one the forwarding task had
    /// applied already would be replaced by this older one.
    fn apply_latest(&self, rx: &watch::Receiver<Option<Arc<UiPush>>>) {
        if let Some(push) = rx.borrow().as_deref() {
            self.apply(push);
        }
    }

    /// Starts showing conversation `id`: drops the held entries and the live state, and from
    /// now on every push of another conversation. Returns what it replaced, for
    /// [`ConvFeed::cancel_request`].
    fn request(&self, id: &str) -> Replaced {
        let mut st = self.lock();
        let rev = st.holder.rev();
        let mut fresh = ConvHolder::default();
        fresh.rev_after(rev);
        // Selecting the conversation already shown keeps its model while it reloads.
        let kept = (st.shown.as_deref() == Some(id))
            .then(|| self.live.borrow().agent.clone())
            .flatten();
        let before = Replaced {
            holder: std::mem::replace(&mut st.holder, fresh),
            shown: st.shown.clone(),
            selected: st.selected.replace(id.to_owned()),
            live: self.live.borrow().clone(),
        };
        self.conversation.send_replace(Arc::new(st.snapshot()));
        self.live.send_replace(Arc::new(UiLive {
            agent: kept,
            ..UiLive::default()
        }));
        before
    }

    /// Withdraws a [`ConvFeed::request`] of `id` whose selection failed: puts back what it
    /// replaced (the held entries, pages loaded earlier included, and the selection), unless a
    /// push of `id` was taken meanwhile; then applies `latest`, the agent's latest push
    /// (unfiltered), so a push dropped while `id` was asked for is not lost.
    fn cancel_request(&self, id: &str, before: Replaced, latest: Option<Arc<UiPush>>) {
        {
            let mut st = self.lock();
            if st.selected.as_deref() != Some(id) || st.shown.as_deref() == Some(id) {
                return;
            }
            let rev = st.holder.rev();
            st.holder = before.holder;
            st.holder.rev_after(rev);
            st.shown = before.shown;
            st.selected = before.selected;
            self.conversation.send_replace(Arc::new(st.snapshot()));
            self.live.send_replace(before.live);
        }
        if let Some(push) = latest {
            self.apply(&push);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// [`AppError::Invalid`] for a conversation id that is not decimal (a Durable conversation id).
fn check_conversation_id(id: &str) -> Result<(), AppError> {
    if valid_conversation_id(id) {
        Ok(())
    } else {
        Err(AppError::Invalid(format!(
            "{:?} is not a conversation id",
            id.chars().take(64).collect::<String>()
        )))
    }
}

/// A runtime `NotFound: …` (an unlisted conversation) as [`AppError::Invalid`]; only the JS
/// error's leading text counts, not `NotFound:` inside another error's (provider) text.
fn not_found(e: AgentError) -> AppError {
    match e {
        AgentError::Runtime(RuntimeError::Js(m)) if unavailable_model(&m).is_some() => {
            model_unavailable(AgentError::Runtime(RuntimeError::Js(m)), false)
        }
        AgentError::Runtime(RuntimeError::Js(m)) if js_message(&m).starts_with("NotFound:") => {
            AppError::Invalid("no such conversation".into())
        }
        e => e.into(),
    }
}

/// A runtime `invalid: … is not a folder` as `<folder> is not a folder` (the path Rust checked,
/// not the runtime's text); anything else through `other`.
fn not_a_folder(
    e: AgentError,
    folder: &str,
    other: impl FnOnce(AgentError) -> AppError,
) -> AppError {
    match e {
        AgentError::Runtime(RuntimeError::Js(m))
            if js_message(&m).starts_with("invalid: ")
                && js_message(&m).ends_with(" is not a folder") =>
        {
            AppError::Invalid(format!("{folder} is not a folder"))
        }
        e => other(e),
    }
}

/// A runtime `ChatListFull: …` as [`AppError::ChatListFull`] (Rust's text, not the runtime's);
/// anything else as `other` has it.
fn chat_list_full(e: AgentError, other: impl FnOnce(AgentError) -> AppError) -> AppError {
    match e {
        AgentError::Runtime(RuntimeError::Js(m)) if js_message(&m).starts_with("ChatListFull:") => {
            AppError::ChatListFull
        }
        e => other(e),
    }
}

/// [`not_found`], and a runtime `UnknownModel: …` as `unknown model <model_id>` (the id Rust
/// checked, not the runtime's text).
fn unknown_model(e: AgentError, model_id: &str) -> AppError {
    match e {
        AgentError::Runtime(RuntimeError::Js(m)) if js_message(&m).starts_with("UnknownModel:") => {
            AppError::Invalid(format!("unknown model {model_id}"))
        }
        e => not_found(e),
    }
}

impl App {
    /// The conversation shown: the held entries assembled into items. Changes when a push,
    /// [`App::load_earlier`] or [`App::open_conversation`] changes them.
    pub fn watch_conversation(&self) -> watch::Receiver<Arc<UiConversation>> {
        self.feed.conversation.subscribe()
    }

    /// The shown conversation's live state, published on every push.
    pub fn watch_live(&self) -> watch::Receiver<Arc<UiLive>> {
        self.feed.live.subscribe()
    }

    /// The conversation list: pinned rows first, then the most recently updated. Runtime-reported
    /// display data (titles cleaned in Rust, F14); it outlives agent restarts.
    pub fn watch_conversations(&self) -> watch::Receiver<Arc<Vec<UiConversationMeta>>> {
        self.feed.conversations.subscribe()
    }

    /// The conversation of the latest accepted push (`None` before the first).
    pub fn selected_conversation(&self) -> Option<String> {
        self.feed.lock().shown.clone()
    }

    /// Creates a conversation on `agent` (a pick: checked, not stored as the default), else on
    /// the stored default ([`App::default_agent`]), in a folder of its own, and
    /// opens it ([`App::open_conversation`]); returns its id. [`AppError::Invalid`] for a pick
    /// Rust refuses (as [`App::configure_conversation`]). [`AppError::ModelUnavailable`] (spec
    /// "No silent fallback"; `default` without `agent`), creating nothing: no default stored,
    /// a provider that is gone or has no key, or a model pi-ai does not list.
    /// [`AppError::ChatListFull`], creating nothing, when the conversation list is full.
    pub async fn new_conversation(&self, agent: Option<AgentChoice>) -> Result<String, AppError> {
        self.new_conversation_in(agent, None).await
    }

    /// [`App::new_conversation`] in `folder` (its working directory; `None`: one of its
    /// own, `/workspace/conversations/<date>-<id>`, which the runtime makes at its first use).
    /// [`AppError::Invalid`] for a folder [`check_folder`] refuses or one that is not a folder.
    pub async fn new_conversation_in(
        &self,
        agent: Option<AgentChoice>,
        folder: Option<String>,
    ) -> Result<String, AppError> {
        if let Some(c) = &agent {
            check_choice(&c.provider, &c.model_id, &c.thinking_level).map_err(AppError::Invalid)?;
        }
        let folder = folder
            .map(|f| check_folder(&f))
            .transpose()
            .map_err(AppError::Invalid)?;
        let id = {
            let slot = self.slot().await;
            self.running(&slot)?
                .create_conversation_in(agent.as_ref(), folder.as_deref())
                .await
                .map_err(|e| {
                    let other = |e| chat_list_full(e, |e| model_unavailable(e, agent.is_none()));
                    match folder.as_deref() {
                        Some(f) => not_a_folder(e, f, other),
                        None => other(e),
                    }
                })?
        };
        self.open_conversation(&id).await?;
        Ok(id)
    }

    /// The model picker's list: pi-ai's chat models of the usable providers only (built-ins in
    /// table order, then custom providers by name; each provider's in catalog order), checked,
    /// capped and cleaned in Rust ([`crate::models::parse_models`]), each with its provider's
    /// name and badge. A custom or extension provider's name is the user's or the extension's
    /// text, so each carries a badge (`Custom`, `Extension`); only a built-in's is unbadged.
    /// Needs the running agent.
    pub async fn models(&self) -> Result<Vec<UiModel>, AppError> {
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let models = agent.models().await?;
        let reg = agent.registry()?;
        Ok(reg
            .usable()
            .into_iter()
            .flat_map(|provider| {
                let name = reg.name(&provider).unwrap_or_default();
                let badge = provider_badge(&reg, &provider);
                models
                    .iter()
                    .filter(|m| m.provider == provider)
                    .map(|m| UiModel {
                        provider: provider.clone(),
                        provider_name: name.clone(),
                        provider_badge: badge.clone(),
                        id: m.id.clone(),
                        name: m.name.clone(),
                        context_window: to_i64(m.context_window),
                        thinking_levels: m.thinking_levels.clone(),
                        images: m.images,
                    })
                    .collect::<Vec<_>>()
            })
            .collect())
    }

    /// Whether any provider is usable: the no-fallback checks' own test ([`crate::app`]), so a
    /// "add a provider" prompt and a refused send agree. Needs the running agent.
    pub async fn has_usable_provider(&self) -> Result<bool, AppError> {
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        Ok(!agent.registry()?.usable().is_empty())
    }

    /// Sets conversation `id`'s provider, model and thinking level from its next request (the
    /// level clamped to the model's, pi-ai `clampThinkingLevel`; the feed's push shows what
    /// applies). [`AppError::Invalid`]: a malformed conversation id, a provider, model id or
    /// level Rust refuses (before any runtime call), `unknown model <id>` for one pi-ai does not
    /// list for that provider, `no such conversation` for an unlisted one.
    pub async fn configure_conversation(
        &self,
        id: &str,
        provider: &str,
        model_id: &str,
        thinking_level: &str,
    ) -> Result<(), AppError> {
        check_conversation_id(id)?;
        check_choice(provider, model_id, thinking_level).map_err(AppError::Invalid)?;
        let slot = self.slot().await;
        self.running(&slot)?
            .configure_conversation(id, provider, model_id, thinking_level)
            .await
            .map_err(|e| unknown_model(e, model_id))?;
        Ok(())
    }

    /// Conversation `id`'s own folder when it has one, `/workspace`, then the directories
    /// directly under `/files/repos`, by name (no symlinks; hidden names and names
    /// [`check_folder`] refuses are left out). What can't be read is left out.
    pub async fn folder_choices(&self, id: &str) -> Vec<String> {
        let own = {
            let slot = self.slot().await;
            match self.running(&slot) {
                Ok(agent) => agent.own_folder(id).await.ok().flatten(),
                Err(_) => None,
            }
        };
        let mut repos: Vec<String> = std::fs::read_dir(self.vfs_root().join("files/repos"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.'))
            .filter_map(|name| check_folder(&format!("/files/repos/{name}")).ok())
            .filter(|p| p.matches('/').count() == 3)
            .collect();
        repos.sort();
        own.and_then(|f| check_folder(&f).ok())
            .into_iter()
            .chain(std::iter::once("/workspace".to_owned()))
            .chain(repos)
            .collect()
    }

    /// Sets conversation `id`'s folder (its working directory) from its next request, and
    /// returns it normalized. [`AppError::Invalid`]: a malformed id, a busy conversation (a
    /// change would reach the turn under way), a folder [`check_folder`] refuses or one that is
    /// not a folder, `no such conversation` for an unlisted one.
    pub async fn set_conversation_folder(
        &self,
        id: &str,
        folder: &str,
    ) -> Result<String, AppError> {
        check_conversation_id(id)?;
        let folder = check_folder(folder).map_err(AppError::Invalid)?;
        let slot = self.slot().await;
        match self
            .running(&slot)?
            .set_conversation_folder(id, &folder)
            .await
        {
            Ok(()) => Ok(folder),
            Err(AgentError::Runtime(RuntimeError::Js(m)))
                if js_message(&m).starts_with("Busy:") =>
            {
                Err(AppError::Invalid(BUSY.into()))
            }
            Err(e) => Err(not_a_folder(e, &folder, not_found)),
        }
    }

    /// The stored default new conversations start from (Settings; owner answer A1), and whether
    /// [`App::models`] lists it (`false` after its key was removed or an update dropped the
    /// model, when [`App::new_conversation`] without a pick is [`AppError::ModelUnavailable`]
    /// until the user picks another). `None` when none is stored or the row cannot be read:
    /// nothing is guessed (spec C5). Needs the running agent, as [`App::set_default_agent`] does.
    pub async fn default_agent(&self) -> Result<Option<(AgentChoice, bool)>, AppError> {
        let stored = {
            let slot = self.slot().await;
            self.running(&slot)?.default_agent()
        };
        let Some(choice) = stored else {
            return Ok(None);
        };
        let available = self
            .models()
            .await?
            .iter()
            .any(|m| m.provider == choice.provider && m.id == choice.model_id);
        Ok(Some((choice, available)))
    }

    /// Stores the default new conversations start from, checked and clamped as
    /// [`App::configure_conversation`] does (the same [`AppError::Invalid`] texts). Existing
    /// conversations keep theirs.
    pub async fn set_default_agent(
        &self,
        provider: &str,
        model_id: &str,
        thinking_level: &str,
    ) -> Result<(), AppError> {
        check_choice(provider, model_id, thinking_level).map_err(AppError::Invalid)?;
        let slot = self.slot().await;
        self.running(&slot)?
            .set_default_agent(provider, model_id, thinking_level)
            .await
            .map_err(|e| unknown_model(e, model_id))?;
        Ok(())
    }

    /// Shows listed conversation `id`: clears the held feed at once, then shows `id`'s pushes
    /// only (a push of the conversation shown before, still in flight, is dropped). An
    /// unlisted or malformed id is [`AppError::Invalid`] and changes nothing.
    pub async fn open_conversation(&self, id: &str) -> Result<(), AppError> {
        check_conversation_id(id)?;
        // One open at a time, so the feed's selection and the agent's always end on the same
        // conversation (overlapping taps, a route and a tap).
        let _one = self.select_lock.lock().await;
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let before = self.feed.request(id);
        match agent.select_conversation(id).await {
            Ok(()) => Ok(()),
            Err(e) => {
                let latest = agent.ui_window().borrow().clone();
                self.feed.cancel_request(id, before, latest);
                Err(not_found(e))
            }
        }
    }

    /// The listed conversations with a message holding every word of `query`. A newer search
    /// ends an older one. Needs a running agent.
    pub async fn search_conversations(
        &self,
        query: &str,
    ) -> Result<UiConversationSearch, AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.search_conversations(query).await?)
    }

    /// The other matches of a search's `query` in conversation `conversation_id`: those in
    /// entries older than `before`, newest first, a page at a time. A newer search ends it.
    /// Needs a running agent.
    pub async fn search_conversation(
        &self,
        query: &str,
        conversation_id: &str,
        before: &str,
    ) -> Result<UiConversationMatches, AppError> {
        check_conversation_id(conversation_id)?;
        if !crate::ui::conversation::valid_entry_id(before) {
            return Err(AppError::Invalid(format!(
                "{:?} is not an entry id",
                before.chars().take(64).collect::<String>()
            )));
        }
        let slot = self.slot().await;
        Ok(self
            .running(&slot)?
            .conversation_matches(query, conversation_id, before)
            .await?)
    }

    /// Renames (`title`: 1 to 200 bytes, no control, format or line-break characters) and/or
    /// pins and/or archives conversation `id`. Refused input is [`AppError::Invalid`].
    pub async fn set_conversation_meta(
        &self,
        id: &str,
        title: Option<String>,
        pinned: Option<bool>,
        archived: Option<bool>,
    ) -> Result<(), AppError> {
        check_conversation_id(id)?;
        let title = match title {
            Some(t) => {
                let t = t.trim();
                if t.is_empty() || t.len() > MAX_TITLE_BYTES || t.chars().any(card_unsafe) {
                    return Err(AppError::Invalid(format!(
                        "a title is 1 to {MAX_TITLE_BYTES} bytes on one line"
                    )));
                }
                Some(t.to_owned())
            }
            None => None,
        };
        let slot = self.slot().await;
        self.running(&slot)?
            .set_conversation_meta(id, title.as_deref(), pinned, archived)
            .await
            .map_err(not_found)
    }

    /// Shows up to [`EARLIER_PAGE`] more entries of the conversation shown: held ones the
    /// conversation leaves out first ([`crate::ui::conversation::MAX_SNAPSHOT_ITEMS`]), else a
    /// page from the runtime before the oldest held one (which needs a running agent). Returns
    /// `false` when nothing was added: nothing can load (`UiConversation::can_load_earlier` is
    /// unset), or the page was empty.
    pub async fn load_earlier(&self) -> Result<bool, AppError> {
        let (oldest, conversation) = {
            let mut st = self.feed.lock();
            if st.switching() {
                // Nothing of the conversation asked for is held yet.
                return Ok(false);
            }
            if st.holder.reveal_earlier() {
                self.feed.conversation.send_replace(Arc::new(st.snapshot()));
                return Ok(true);
            }
            match (st.holder.oldest(), &st.shown) {
                (Some(id), Some(c)) if st.holder.can_load_earlier() => (id.to_owned(), c.clone()),
                _ => return Ok(false),
            }
        };
        let (entries, more) = {
            let slot = self.slot().await;
            self.running(&slot)?
                .entries_before(&oldest, EARLIER_PAGE, Some(&conversation))
                .await
                .map_err(not_found)?
        };
        let mut st = self.feed.lock();
        // A push replaced the held entries meanwhile, or another conversation is shown: this
        // page no longer joins them.
        if st.holder.oldest() != Some(oldest.as_str())
            || st.shown.as_deref() != Some(conversation.as_str())
            || st.switching()
        {
            return Ok(true);
        }
        let added = st.holder.prepend_page(entries, more);
        self.feed.conversation.send_replace(Arc::new(st.snapshot()));
        Ok(added)
    }

    /// Shows up to [`EARLIER_PAGE`] entries after the held ones, for a window that is away from
    /// the newest end ([`UiConversation::has_later`]). Returns `false` when nothing was added.
    pub async fn load_later(&self) -> Result<bool, AppError> {
        let (newest, conversation) = {
            let st = self.feed.lock();
            match (st.holder.newest(), &st.shown) {
                (Some(id), Some(c)) if st.holder.has_later() && !st.switching() => {
                    (id.to_owned(), c.clone())
                }
                _ => return Ok(false),
            }
        };
        let (entries, more) = {
            let slot = self.slot().await;
            self.running(&slot)?
                .entries_after(&newest, EARLIER_PAGE, &conversation)
                .await
                .map_err(not_found)?
        };
        let mut st = self.feed.lock();
        // The window moved meanwhile: this page no longer joins it.
        if !st.holder.has_later()
            || st.holder.newest() != Some(newest.as_str())
            || !st.shows(&conversation)
        {
            return Ok(true);
        }
        let added = st.holder.append_page(entries, more);
        self.feed.conversation.send_replace(Arc::new(st.snapshot()));
        Ok(added)
    }

    /// Shows the newest end of the conversation shown again. Needs no runtime.
    pub fn show_latest(&self) {
        let mut st = self.feed.lock();
        if st.holder.show_latest() {
            self.feed.conversation.send_replace(Arc::new(st.snapshot()));
        }
    }

    /// [`App::show_latest`], if `conversation` is the one shown: what the user starts there
    /// appears at its newest end.
    pub(crate) fn show_latest_of(&self, conversation: &str) {
        if self.submit_target().as_deref() == Some(conversation) {
            self.show_latest();
        }
    }

    /// Makes conversation `conversation_id`'s entry `entry_id` part of what is shown, and
    /// publishes the conversation: reveals it if held, else holds a page on each side of it.
    /// Needs a running agent, for a held entry too. `false` when the conversation shown is or
    /// becomes another, or it has no such entry.
    pub async fn show_entry(
        &self,
        conversation_id: &str,
        entry_id: &str,
    ) -> Result<bool, AppError> {
        check_conversation_id(conversation_id)?;
        let target: u64 = crate::ui::conversation::valid_entry_id(entry_id)
            .then(|| entry_id.parse().ok())
            .flatten()
            .ok_or_else(|| AppError::Invalid("that is not an entry id".into()))?;
        {
            // The window of a conversation just opened is sent before the open returns, but
            // the feed may not have taken it yet.
            let slot = self.slot().await;
            self.feed.apply_latest(&self.running(&slot)?.ui_window());
        }
        {
            let mut st = self.feed.lock();
            if !st.shows(conversation_id) {
                return Ok(false);
            }
            if let Some(revealed) = st.holder.reveal_entry(entry_id) {
                if revealed {
                    self.feed.conversation.send_replace(Arc::new(st.snapshot()));
                }
                return Ok(true);
            }
        }
        let ((mut entries, earlier), (after, later)) = {
            let slot = self.slot().await;
            let agent = self.running(&slot)?;
            // The first page ends with the entry itself.
            let before = agent
                .entries_before(
                    &(target + 1).to_string(),
                    EARLIER_PAGE,
                    Some(conversation_id),
                )
                .await
                .map_err(not_found)?;
            let after = agent
                .entries_after(entry_id, EARLIER_PAGE, conversation_id)
                .await
                .map_err(not_found)?;
            (before, after)
        };
        if !entries.iter().any(|e| e.id() == entry_id) {
            return Ok(false);
        }
        entries.extend(after);
        let mut st = self.feed.lock();
        if !st.shows(conversation_id) {
            return Ok(false);
        }
        st.holder.jump(entries, earlier, later, entry_id);
        self.feed.conversation.send_replace(Arc::new(st.snapshot()));
        Ok(true)
    }

    /// A piece of the whole text of the item keyed `key` of the conversation shown, from
    /// `offset` ([`UiEntryText::next`], or 0). An item that is not shown at offset 0 is
    /// [`AppError::Invalid`]; later pieces are read though it has left since. Needs a running
    /// agent.
    pub async fn entry_text(&self, key: &str, offset: i64) -> Result<UiEntryText, AppError> {
        let reading = self.reading(key, offset > 0)?;
        let slot = self.slot().await;
        self.running(&slot)?
            .entry_text(
                &reading.conversation,
                &reading.entry_ids,
                reading.call_id.as_deref(),
                offset.max(0),
            )
            .await
            .map_err(not_found)
    }

    /// A piece of the whole text behind a cut value of the waiting approval `id`'s card, from
    /// `offset` (0, or the piece's `next`). `field` is `"agent_says"` or one of the card's field
    /// names; the text is read from the stored approval, the same one the card's view is cut
    /// from. A gone approval or another name is [`AppError::Invalid`]. Needs a running agent.
    pub async fn approval_text(
        &self,
        id: &str,
        field: &str,
        offset: i64,
    ) -> Result<UiEntryText, AppError> {
        let slot = self.slot().await;
        let pending = self.running(&slot)?.approvals().pending()?;
        let whole = pending
            .iter()
            .find(|p| p.id.0 == id)
            .and_then(|p| approval_whole_text(p, field))
            .ok_or_else(|| AppError::Invalid("that text is no longer there".into()))?;
        piece(&whole, offset)
    }

    /// Where item `key`'s text is: as found before when `again`, else from what is shown.
    fn reading(&self, key: &str, again: bool) -> Result<Reading, AppError> {
        let mut st = self.feed.lock();
        if let Some(reading) = st.reading.as_ref().filter(|r| again && r.key == key) {
            return Ok(reading.clone());
        }
        let gone = || AppError::Invalid("that message is no longer shown".into());
        let conversation = st
            .shown
            .clone()
            .filter(|_| !st.switching())
            .ok_or_else(gone)?;
        let item = st
            .holder
            .snapshot()
            .items
            .into_iter()
            .find(|i| i.key == key)
            .ok_or_else(gone)?;
        let (entry_ids, call_id) = match item.tool {
            // `tool:<entry id>:<call id>`: the call's entry, then its result's.
            Some(tool) => {
                let entry = key
                    .split(':')
                    .nth(1)
                    .filter(|e| crate::ui::conversation::valid_entry_id(e))
                    .ok_or_else(gone)?;
                let mut ids = vec![entry.to_owned()];
                ids.extend(tool.result_id.filter(|r| r != entry));
                (ids, Some(tool.call_id))
            }
            None => (vec![item.key], None),
        };
        let reading = Reading {
            key: key.to_owned(),
            conversation,
            entry_ids,
            call_id,
        };
        st.reading = Some(reading.clone());
        Ok(reading)
    }

    /// The conversation the UI asked for or shows (`None` before the first push).
    pub(crate) fn submit_target(&self) -> Option<String> {
        self.feed.lock().target().cloned()
    }

    /// `id` as a conversation a submission may go to: never root's, never empty.
    pub(crate) fn visible_target(id: &str) -> Result<String, AppError> {
        if visible_conversation_id(id) {
            Ok(id.to_owned())
        } else {
            Err(AppError::Invalid("no conversation is shown".into()))
        }
    }

    /// The conversation a submission goes to, read once (preflight P1): the one asked for or
    /// shown, else the one `agent` shows; never root's (`Invalid`).
    pub(crate) fn resolve_target(&self, agent: &crate::agent::Agent) -> Result<String, AppError> {
        Self::visible_target(
            &self
                .submit_target()
                .or_else(|| agent.selected_conversation())
                .unwrap_or_default(),
        )
    }

    /// Submits text from the composer, with `attachments` (VFS paths [`App::import_attachment`]
    /// returned: each in the target conversation's own `/inbox/attachments/<id>/`, existing), to
    /// the conversation shown, under a fresh request id (`"ui_"` and 16 random hex
    /// digits), and waits until it is answered or parks. A refused attachment submits nothing.
    pub async fn submit_text(
        &self,
        text: &str,
        attachments: Vec<String>,
    ) -> Result<SubmitOutcome, AppError> {
        let id = request_id()?;
        self.submit_with(None, text, &id, &attachments, None, None, None)
            .await
    }

    /// Submits to `conversation`, the one the composer showed when Send was tapped, with
    /// `skill`, the skill chosen in the composer's picker (plan 2d
    /// Task 4, owner answer 6): refused unless it is on now (`NotFound: no skill named <name>
    /// is on`, code `invalid`; over 128 KiB of `SKILL.md`, `LimitExceeded: …`, code `limit`),
    /// before anything is admitted. The turn's user message is upstream's skill block followed
    /// by the text; the transcript shows a `Skill: <name>` chip and the text only
    /// ([`crate::ui::api::types::UiItem::skill`]).
    ///
    /// With `template`, a prompt template picked in the composer (plan 2f Task 2), the text is
    /// first expanded by `/files/prompts/<template>.md` as it is now; one that is not there is
    /// `NotFound: no prompt named <name>` (code `invalid`), an expansion over 256 KiB
    /// `LimitExceeded: the prompt expands to <n> bytes; at most 262144` (code `limit`), and
    /// nothing is admitted then. With a skill too, the expansion follows the skill block. The
    /// transcript shows the expansion and a `Prompt: <name>` label
    /// ([`crate::ui::api::types::UiItem::template`]).
    pub async fn submit_composer(
        &self,
        conversation: &str,
        text: &str,
        attachments: Vec<String>,
        skill: Option<String>,
        template: Option<String>,
    ) -> Result<SubmitOutcome, AppError> {
        let id = request_id()?;
        let held = UiDraft {
            text: text.to_owned(),
            attachments: attachments.iter().map(|p| draft_attachment(p)).collect(),
            skill: skill.clone(),
            template: template.clone(),
            template_hint: None,
        };
        let policy = self.begin_send(conversation, &id, held).await?;
        let stored = AtomicBool::new(false);
        let admitted: crate::agent::Admitted<'_> = Box::pin(async {
            stored.store(true, Ordering::SeqCst);
            self.end_send(&policy, conversation, &id);
        });
        let result = self
            .submit_with(
                Some(conversation),
                text,
                &id,
                &attachments,
                skill.as_deref(),
                template.as_deref(),
                Some(admitted),
            )
            .await;
        // Refused before admission, it is the composer's to put back.
        if !stored.load(Ordering::SeqCst) {
            self.end_send(&policy, conversation, &id);
            return result;
        }
        // Stored, so an error must not read as "nothing was admitted": the composer would put the message back and
        // it would be sent twice. Only the run's own outcome (`Unanswered: …`) stays an error.
        match result {
            Err(e) if run_failure(&e).is_none() => {
                log::warn!(target: "pidroid::ui", "a stored message's turn ended without an outcome: {e}");
                Ok(SubmitOutcome::Interrupted)
            }
            result => result,
        }
    }

    /// Take back: withdraws waiting send `send` of conversation `conversation_id`; `false` when it has already been
    /// sent.
    pub async fn take_back(&self, conversation_id: &str, send: &str) -> Result<bool, AppError> {
        check_conversation_id(conversation_id)?;
        let slot = self.slot().await;
        Ok(self
            .running(&slot)?
            .take_back(conversation_id, send)
            .await?)
    }

    /// The withdrawn sends of conversation `conversation_id` that its stored draft does not hold yet, in send order.
    pub async fn returned_sends(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<UiReturnedSend>, AppError> {
        check_conversation_id(conversation_id)?;
        let held = self.held_sends(conversation_id).await?;
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let v = agent.withdrawn_sends(conversation_id).await?;
        let sends: Vec<WithdrawnSend> = serde_json::from_value(v)
            .map_err(|e| AgentError::BadResult(format!("withdrawnSends: {e}")))?;
        let (old, new): (Vec<_>, Vec<_>) = sends.into_iter().partition(|s| held.contains(&s.id));
        // Held already (the app was killed before the runtime was told): only forgotten.
        if !old.is_empty() {
            let ids: Vec<String> = old.into_iter().map(|s| s.id).collect();
            agent.forget_withdrawn(conversation_id, &ids).await?;
            drop(slot);
            self.set_draft_holding(conversation_id, None, &[]).await?;
        }
        Ok(new
            .into_iter()
            .map(|s| UiReturnedSend {
                id: s.id,
                text: s.text,
                attachments: s.attachments.iter().map(|p| draft_attachment(p)).collect(),
                skill: s.skill,
                template: s.template,
            })
            .collect())
    }

    /// Stores `draft`, which now holds withdrawn sends `ids`, and has the runtime forget them. A kill between the two
    /// neither loses a message nor hands it back twice.
    pub async fn take_returned(
        &self,
        conversation_id: &str,
        draft: UiDraft,
        ids: Vec<String>,
    ) -> Result<(), AppError> {
        check_conversation_id(conversation_id)?;
        self.set_draft_holding(conversation_id, Some(&draft), &ids)
            .await?;
        {
            let slot = self.slot().await;
            self.running(&slot)?
                .forget_withdrawn(conversation_id, &ids)
                .await?;
        }
        self.set_draft_holding(conversation_id, None, &[]).await
    }

    /// The prompt templates for the composer's Prompts section
    /// ([`crate::agent::Agent::prompt_templates`]: capped and cleaned untrusted text).
    /// [`AppError::NotRunning`] while the runtime is not running (plan 2f Decision 4: the list
    /// is the runtime's, and an empty one would claim there are none).
    pub async fn prompt_templates(&self) -> Result<Vec<UiTemplate>, AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.prompt_templates().await?)
    }

    /// Conversation `conversation` as one Markdown file for Save and Share (plan 2f Task 5,
    /// spec "Markdown export"), exported at `exported_at` (the phone's local time,
    /// `yyyy-mm-dd hh:mm`, else [`AppError::Invalid`]): the runtime's `exportMarkdown`
    /// ([`crate::agent::Agent::export_markdown`]; [`AppError::NotRunning`] without a runtime),
    /// at most [`MAX_EXPORT_BYTES`] (checked again here: `LimitExceeded: the conversation is
    /// over 8 MiB as Markdown`), staged as [`export_file_name`] in
    /// [`AppConfig::export_staging`], which is emptied first. An unknown conversation is
    /// [`AppError::Invalid`]. Trusted UI only; no host function reaches it.
    ///
    /// [`AppConfig::export_staging`]: crate::app::AppConfig::export_staging
    pub async fn export_markdown(
        &self,
        conversation: &str,
        exported_at: &str,
    ) -> Result<UiExportFile, AppError> {
        check_conversation_id(conversation)?;
        if !export_md::valid_exported_at(exported_at) {
            return Err(AppError::Invalid(
                "the export time is not yyyy-mm-dd hh:mm".into(),
            ));
        }
        let Some(staging) = self.cfg.export_staging.clone() else {
            return Err(AppError::Invalid("no export staging directory".into()));
        };
        let (title, markdown) = {
            let slot = self.slot().await;
            self.running(&slot)?
                .export_markdown(conversation, exported_at)
                .await
                .map_err(|e| match e {
                    AgentError::Runtime(RuntimeError::Js(m))
                        if js_message(&m).starts_with("LimitExceeded:") =>
                    {
                        AppError::LimitExceeded(export_md::EXPORT_LIMIT_TEXT.into())
                    }
                    e => not_found(e),
                })?
        };
        if markdown.len() > MAX_EXPORT_BYTES {
            return Err(AppError::LimitExceeded(export_md::EXPORT_LIMIT_TEXT.into()));
        }
        let name = export_file_name(&title, &exported_at[..10]);
        let bytes = markdown.len() as i64;
        let (path, name) = tokio::task::spawn_blocking(move || {
            export_md::stage(&staging, &name, &markdown).map(|p| (p, name))
        })
        .await
        .map_err(|e| AppError::Failed(format!("export: {e}")))??;
        Ok(UiExportFile {
            path: path.to_string_lossy().into_owned(),
            name,
            bytes,
        })
    }

    /// Conversation `conversation` as one bug report for Share (the owner's request: the whole
    /// conversation as unmodified raw data): a `.zip` of its stored rows
    /// ([`export_bug::write`]), built here from the data directory's databases, never by the
    /// runtime, with every saved secret's value replaced by `[redacted]`. `exported_at` is the
    /// phone's local time (`yyyy-mm-dd hh:mm`, else [`AppError::Invalid`]); `context` is what the
    /// host says of the build. At most [`export_bug::MAX_BUG_REPORT_BYTES`] compressed
    /// ([`AppError::LimitExceeded`]). Staged as [`export_bug::bug_report_file_name`] in
    /// [`AppConfig::export_staging`], which is emptied first. An unlisted conversation is
    /// [`AppError::Invalid`]; [`AppError::NotRunning`] without an agent. Trusted UI only.
    ///
    /// [`AppConfig::export_staging`]: crate::app::AppConfig::export_staging
    pub async fn export_bug_report(
        &self,
        conversation: &str,
        exported_at: &str,
        context: super::debug_info::HostInfo,
    ) -> Result<UiBugReportFile, AppError> {
        check_conversation_id(conversation)?;
        if !export_md::valid_exported_at(exported_at) {
            return Err(AppError::Invalid(
                "the export time is not yyyy-mm-dd hh:mm".into(),
            ));
        }
        let Some(staging) = self.cfg.export_staging.clone() else {
            return Err(AppError::Invalid("no export staging directory".into()));
        };
        let title = self
            .watch_conversations()
            .borrow()
            .iter()
            .find(|c| c.id == conversation)
            .map(|c| c.title.clone())
            .ok_or_else(|| AppError::Invalid("no such conversation".into()))?;
        let (root, secrets) = {
            let slot = self.slot().await;
            let agent = self.running(&slot)?;
            let secrets = agent
                .secrets()
                .secret_values()
                .map_err(|e| AppError::Failed(format!("Could not read the saved keys: {e}")))?;
            (agent.data_root(), secrets)
        };
        let conversation = conversation.to_owned();
        let exported_at = exported_at.to_owned();
        let now_ms = crate::broker::Clock::now_ms(&crate::broker::SystemClock) as i64;
        // The title is the user's first message: it may hold a key, so the file name, the subject
        // and the subject are built from the redacted one ([`export_bug::write`] redacts the
        // manifest's).
        let shared = export_bug::redact_title(&secrets, &title);
        let name = export_bug::bug_report_file_name(&shared, &exported_at[..10]);
        let subject = export_bug::bug_report_subject(&shared);
        let (path, bytes) = tokio::task::spawn_blocking(move || {
            export_md::clear_staging(&staging)?;
            let path = staging.join(&name);
            let summary = export_bug::write(
                &export_bug::BugReport {
                    root: &root,
                    conversation: &conversation,
                    title: &title,
                    context: &context,
                    exported_at: &exported_at,
                    exported_at_ms: now_ms,
                    secrets: &secrets,
                    max_bytes: export_bug::MAX_BUG_REPORT_BYTES,
                    trusted_process: crate::trusted_supervisor::ENABLED,
                },
                &path,
            )
            .map_err(|e| match e {
                export_bug::BugReportError::TooLarge => {
                    AppError::LimitExceeded(export_bug::BUG_REPORT_LIMIT_TEXT.into())
                }
                export_bug::BugReportError::NoConversation => {
                    AppError::Invalid("no such conversation".into())
                }
                export_bug::BugReportError::Failed(m) => AppError::Failed(m),
            })?;
            Ok::<_, AppError>((path, summary.bytes as i64))
        })
        .await
        .map_err(|e| AppError::Failed(format!("export: {e}")))??;
        Ok(UiBugReportFile {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            bytes,
            subject,
        })
    }

    /// Sends a surface's renderer message to the agent as a turn (plan 1d Task 16: upstream's
    /// renderer→agent path; the runtime frames it as data) and waits until it is answered or
    /// parks. Checked here: `message_json` is at most [`MAX_UI_MESSAGE`] bytes of a JSON object
    /// with `"version": "1.0"` and exactly one of `action` (its `name` a string of at most
    /// [`MAX_ACTION_NAME`] bytes, its `context` an object, its `surfaceId` the surface key unless
    /// that is a tool view's) and `error` (an object); the surface key is a surface id or a tool
    /// item's key ([`check_surface_key`]); anything else is
    /// [`AppError::Invalid`]. The turn goes to the given conversation, else the one shown (never
    /// root: the runtime refuses it), under request id `"act_"` and 16 random hex digits.
    ///
    /// [`SubmitOutcome::Dropped`] (no turn): an error from a tool view, or from a surface of
    /// another conversation than the one shown (only inline surfaces of the conversation shown
    /// report errors; the UI logs Home's in debug builds), and what the runtime drops (see
    /// [`crate::agent::Agent::submit_ui_message`]: an error from a render already reported or
    /// not the newest, or past the cap). An error without a valid `render_id` (the entry
    /// id of the `render_ui` result that drew the surface) is [`AppError::Invalid`].
    pub async fn submit_ui_message(&self, m: UiRendererMessage) -> Result<SubmitOutcome, AppError> {
        check_surface_key(&m.surface_key)?;
        if let Some(c) = &m.conversation_id {
            check_conversation_id(c)?;
        }
        let message = check_ui_message(&m.message_json, &m.surface_key)?;
        let target = self.submit_target();
        let conversation = m.conversation_id.clone().or(target.clone());
        // What a tap starts shows at the newest end.
        if message.get("action").is_some() {
            if let Some(conversation) = &conversation {
                self.show_latest_of(conversation);
            }
        }
        if let Some(slot_key) = parse_slot_key(&m.surface_key) {
            return self.run_slot_action(slot_key, conversation, &message).await;
        }
        if let Some((run, n)) = parse_custom_key(&m.surface_key) {
            // A tap inside a custom input is its answer; a renderer error is not sent.
            let Some(action) = message.get("action") else {
                return Ok(SubmitOutcome::Dropped);
            };
            let id = crate::asks::dialog_id(run, n);
            return match self
                .answer_ask(&id, Answer::Dialog(Some(action.clone())))
                .await
            {
                Ok(()) => Ok(SubmitOutcome::Answered),
                Err(AppError::Invalid(why)) if why == NOT_SHOWING => Ok(SubmitOutcome::Dropped),
                Err(e) => Err(e),
            };
        }
        if message.get("error").is_some()
            && (m.surface_key.starts_with(TOOL_KEY_PREFIX)
                || (target.is_some() && conversation != target))
        {
            if cfg!(debug_assertions) {
                log::debug!(target: LOG, "surface {} error not sent: {}", m.surface_key, m.message_json);
            }
            return Ok(SubmitOutcome::Dropped);
        }
        // An error names the render that drew the surface (its `render_ui` result's entry id):
        // the runtime reports each render once, and only the newest render of that surface.
        let render = if message.get("error").is_some() {
            match m.render_id.as_deref() {
                Some(r) if crate::ui::conversation::valid_entry_id(r) => Some(r),
                _ => {
                    return Err(AppError::Invalid(
                        "a surface error names the render_ui result (an entry id) that drew it"
                            .into(),
                    ))
                }
            }
        } else {
            None
        };
        let id = prefixed_id("act_")?;
        let slot = self.slot().await;
        self.running(&slot)?
            .submit_ui_message(
                conversation.as_deref(),
                &m.surface_key,
                &message,
                &id,
                render,
            )
            .await
            .map_err(not_found)
    }

    /// A tap on a notification that carried `tap: {taskId, key}`: delivers it to the task that
    /// posted the notification ([`crate::agent::Agent::notification_tapped`]). Returns the runtime's
    /// answer (`delivered`, or `closed` / `not_found` for a stale or forged tap, which is no error).
    /// `Invalid`: a `task_id` or `key` of the wrong form (any other failure is the usual agent error:
    /// a stopped agent, a runtime failure).
    pub async fn notification_tapped(&self, task_id: &str, key: &str) -> Result<String, AppError> {
        crate::device::kinds::check_tap(&serde_json::json!({ "taskId": task_id, "key": key }))
            .map_err(|e| AppError::Invalid(format!("notification tap: {e}")))?;
        let slot = self.slot().await;
        self.running(&slot)?
            .notification_tapped(task_id, key)
            .await
            .map_err(AppError::from)
    }

    /// A tap on an extension's slot surface (spec §5.6 "Routing"): runs the `onAction` of the
    /// extension that holds the tapped entry in Rust's slot store ([`Agent::run_extension`]),
    /// in `conversation`, and returns [`SubmitOutcome::Answered`] once the run has started
    /// (not when it ends); no model turn. The owner is the store's, never the message's: a tap
    /// on an entry the conversation does not show is [`SubmitOutcome::Dropped`], and so is a
    /// renderer error from a slot surface. A tap with no conversation is
    /// [`AppError::Invalid`]. A suspended agent is reopened first ([`App::slot`]).
    ///
    /// [`Agent::run_extension`]: crate::agent::Agent::run_extension
    async fn run_slot_action(
        &self,
        (slot, ext, key): (SlotName, &str, &str),
        conversation: Option<String>,
        message: &serde_json::Value,
    ) -> Result<SubmitOutcome, AppError> {
        let Some(action) = message.get("action") else {
            if cfg!(debug_assertions) {
                log::debug!(target: LOG, "slot surface {slot:?}/{ext}/{key} error not sent: {message}");
            }
            return Ok(SubmitOutcome::Dropped);
        };
        let Some(conversation) = conversation else {
            return Err(AppError::Invalid(
                "a tap on a slot surface names its conversation".into(),
            ));
        };
        let guard = self.slot().await;
        let agent = self.running(&guard)?;
        let order = agent.ext_load_order();
        let owner = agent
            .surfaces()
            .slots_for(&conversation, &order)?
            .into_iter()
            .find(|e| e.slot == slot && e.ext == ext && e.key == key)
            .map(|e| e.ext);
        let Some(owner) = owner else {
            return Ok(SubmitOutcome::Dropped);
        };
        let request = RunRequest::Action {
            ext: owner,
            slot: slot.as_str().to_owned(),
            key: key.to_owned(),
            action: action.clone(),
        };
        agent
            .run_extension(&conversation, request)
            .await
            .map_err(not_found)?;
        Ok(SubmitOutcome::Answered)
    }

    /// Retries conversation `conversation_id`'s failed run (its `pi.live.runFailure`) with a
    /// Durable `continue` under a fresh request id; the inputs queued behind the failed run join
    /// it. Waits until it is answered or parks. `Invalid`: a malformed or unlisted conversation, a
    /// busy one (`The conversation is busy. Try again when it is idle.`), or one with no failure
    /// (`Nothing to retry`).
    pub async fn retry_conversation(&self, conversation_id: &str) -> Result<(), AppError> {
        check_conversation_id(conversation_id)?;
        let id = request_id()?;
        // The run shows at the newest end.
        self.show_latest_of(conversation_id);
        let slot = self.slot().await;
        match self
            .running(&slot)?
            .retry_conversation(conversation_id, &id)
            .await
        {
            Ok(_) => Ok(()),
            Err(AgentError::Runtime(RuntimeError::Js(m)))
                if js_message(&m).starts_with("Busy:") =>
            {
                Err(AppError::Invalid(BUSY.into()))
            }
            Err(AgentError::Runtime(RuntimeError::Js(m)))
                if js_message(&m).starts_with(NOTHING_TO_RETRY) =>
            {
                Err(AppError::Invalid(NOTHING_TO_RETRY.into()))
            }
            Err(e) => Err(not_found(e)),
        }
    }

    /// Retries the conversation of `RunFailed` notice `id` ([`App::retry_conversation`]), then
    /// dismisses the notice. `Invalid`: a notice that is gone or of another kind. Only a busy
    /// conversation, a stopped agent or a model pi-ai no longer lists (`ModelUnavailable`: the
    /// user picks another first) keeps the notice (try again later); `Nothing to retry`
    /// (the failure is resolved) dismisses it and succeeds; any other outcome dismisses it and
    /// is returned (a run that failed again gets its own notice).
    pub async fn retry_notice(&self, id: i64) -> Result<(), AppError> {
        let conversation = {
            let slot = self.slot().await;
            let notices = self.running(&slot)?.notices()?;
            notices
                .iter()
                .find(|n| n.id == id)
                .and_then(|n| notice_conversation(n).map(str::to_owned))
                .ok_or_else(|| {
                    AppError::Invalid("only a failed-run notice can be retried".into())
                })?
        };
        let res = match self.retry_conversation(&conversation).await {
            Err(AppError::Invalid(m)) if m == BUSY => return Err(AppError::Invalid(m)),
            res @ Err(AppError::NotRunning(_) | AppError::ModelUnavailable { .. }) => return res,
            Err(AppError::Invalid(m)) if m == NOTHING_TO_RETRY => Ok(()),
            res => res,
        };
        self.dismiss_notice(id).await?;
        res
    }

    /// **Stop them** on `TasksBlocked` notice `id`: aborts every task blocked on a missing
    /// definition and dismisses the notice ([`crate::agent::Agent::stop_blocked_tasks`]; each
    /// settles `orphaned`). `Invalid`: a notice that is gone or of another kind, or an
    /// extension that is on is still loading.
    pub async fn stop_blocked_tasks(&self, id: i64) -> Result<(), AppError> {
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        if !agent
            .notices()?
            .iter()
            .any(|n| n.id == id && n.kind == NoticeKind::TasksBlocked)
        {
            return Err(AppError::Invalid(
                "only a blocked-tasks notice can stop tasks".into(),
            ));
        }
        match agent.stop_blocked_tasks(id).await {
            Ok(_) => Ok(()),
            Err(AgentError::Extension(ExtError::Invalid(why))) => Err(AppError::Invalid(why)),
            Err(e) => Err(e.into()),
        }
    }

    /// `<data>/vfs`.
    pub(crate) fn vfs_root(&self) -> std::path::PathBuf {
        self.cfg.agent.data_dir.join("vfs")
    }

    /// Moves `src` into `/inbox/<kind>/<conversation_id>/<stamp>/<safe name>` and returns that
    /// VFS path; `kind` is `attachments` (picked in the composer; the only kind, share-in is
    /// deferred), `conversation_id` the conversation shown (the file belongs to it: only its
    /// submissions take it; root's is `Invalid`), and `name` the provider's display name,
    /// sanitized here (Review Focus 2). F3: `src` must be a
    /// regular, non-symlink file directly inside [`AppConfig::attachments_staging`] (opened
    /// with `O_NOFOLLOW`), of any size; anything else is [`AppError::Invalid`] and moves
    /// nothing. A staged file that is not imported is deleted. Needs no running agent.
    ///
    /// [`AppConfig::attachments_staging`]: crate::app::AppConfig::attachments_staging
    pub async fn import_attachment(
        &self,
        kind: &str,
        conversation_id: &str,
        name: &str,
        src: &std::path::Path,
    ) -> Result<String, AppError> {
        let kind = attachments::ImportKind::parse(kind)?;
        let Some(staging) = self.cfg.attachments_staging.clone() else {
            return Err(AppError::Invalid("no staging directory".into()));
        };
        let vfs_root = self.vfs_root();
        let clock = self.cfg.agent.clock.clone();
        let (conversation, name, src) =
            (conversation_id.to_owned(), name.to_owned(), src.to_owned());
        tokio::task::spawn_blocking(move || {
            attachments::import(
                &vfs_root,
                &staging,
                clock.as_ref(),
                kind,
                &conversation,
                &name,
                &src,
            )
        })
        .await
        .map_err(|e| AppError::Io(format!("import: {e}")))?
    }
}

/// The tool name a surface link's approval card shows.
const LINK_TOOL: &str = "openUrl";

/// The platform cannot open links (no device, no handler, or a reply off the contract).
const CANNOT_OPEN: &str = "This device cannot open links.";

/// Opens the link of `req` (a validated `call /device/open` request) on the platform, its
/// reply checked against the op's result contract ([`crate::device::call_checked`]). Kotlin's
/// own failure (no app opens the link) is its text.
async fn open_on_device(agent: &crate::agent::Agent, req: &Request) -> Result<(), AppError> {
    let device = agent
        .device()
        .ok_or_else(|| AppError::Failed(CANNOT_OPEN.into()))?;
    let src = crate::device::decl::sources()
        .get(req.path().as_str())
        .filter(|s| s.path == "/device/open")
        .ok_or_else(|| AppError::Invalid("not a link".into()))?;
    let op = src
        .ops
        .get("open")
        .ok_or_else(|| AppError::Failed(CANNOT_OPEN.into()))?;
    // The platform takes the op's arguments without the op.
    let mut args = req.args().clone();
    args.remove("op");
    let args = serde_json::Value::Object(args);
    tokio::task::spawn_blocking(move || {
        crate::device::call_checked(device.as_ref(), src, "open", op, &args, None)
    })
    .await
    .map_err(|e| AppError::Failed(format!("opening the link: {e}")))?
    .map(|_| ())
    .map_err(|e| match e {
        crate::device::DeviceError::DeviceError { detail } => AppError::Failed(detail),
        _ => AppError::Failed(CANNOT_OPEN.into()),
    })
}

/// [`App::retry_conversation`] and [`App::set_conversation_folder`] on a busy conversation.
const BUSY: &str = "The conversation is busy. Try again when it is idle.";
/// [`App::retry_conversation`] on a conversation without a failed run.
const NOTHING_TO_RETRY: &str = "Nothing to retry";

/// A JS error's message without the `Error: ` its text starts with.
fn js_message(m: &str) -> &str {
    m.strip_prefix("Error: ").unwrap_or(m)
}

/// What the runtime's submit throws when it admitted the input and then the run failed
/// (`harness-adapter.ts`: `Unanswered: <reason>[: <cause>]`).
const UNANSWERED: &str = "Unanswered: ";

/// The reason of a submission whose input was admitted and whose run then failed (the
/// runtime's `Unanswered: …`), for the UI's `Failed` (P19); `None` for every other error, which
/// means nothing was admitted.
pub(crate) fn run_failure(e: &AppError) -> Option<String> {
    match e {
        AppError::Agent(AgentError::Runtime(RuntimeError::Js(m))) => {
            js_message(m).strip_prefix(UNANSWERED).map(str::to_owned)
        }
        _ => None,
    }
}

/// A fresh request id: `"ui_"` and 16 random hex digits.
fn request_id() -> Result<String, AppError> {
    prefixed_id("ui_")
}

/// `prefix` and 16 random hex digits.
fn prefixed_id(prefix: &str) -> Result<String, AppError> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| AppError::Invalid(format!("random: {e}")))?;
    Ok(b.iter().fold(String::from(prefix), |mut s, b| {
        s.push_str(&format!("{b:02x}"));
        s
    }))
}

/// The largest renderer message [`App::submit_ui_message`] takes, in bytes.
pub const MAX_UI_MESSAGE: usize = 16 * 1024;
/// The longest action name, in bytes.
pub const MAX_ACTION_NAME: usize = 128;
/// The longest call id of a tool view's surface key, in bytes.
pub const MAX_CALL_ID: usize = 256;
/// A tool view's surface key: this and the call id.
const TOOL_KEY_PREFIX: &str = "tool:";

/// The longest tool view surface key after `tool:`: the item's entry id (at most 16 digits),
/// `:` and its call id (a tool item's key, `ui::conversation`).
const MAX_TOOL_KEY: usize = 17 + MAX_CALL_ID;

/// An extension slot surface's key: this, then `<slot>:<ext>:<key>`.
const SLOT_KEY_PREFIX: &str = "slot:";

/// An extension run's custom input's surface key: this, then `<run id>:<n>`.
const CUSTOM_KEY_PREFIX: &str = "custom:";

/// The run id and dialog number of custom-input surface key `key` (`custom:<run id>:<n>`, the
/// run id a Durable task id, `n` from 1); `None` for any other key.
fn parse_custom_key(key: &str) -> Option<(&str, u32)> {
    let (run, n) = key.strip_prefix(CUSTOM_KEY_PREFIX)?.split_once(':')?;
    if !valid_run_id(run) {
        return None;
    }
    let parsed = n
        .parse::<u32>()
        .ok()
        .filter(|p| *p > 0 && p.to_string() == n)?;
    Some((run, parsed))
}

/// Whether `id` looks like a Durable task id: 1 to 20 ASCII digits.
fn valid_run_id(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

/// The answer a tapped `action` is, as the dialog's ask keeps it: its `name` and `context`, which go to the run, and
/// the `sourceComponentId` of the button when the action names one, which does not: a name and a context can be those
/// of two buttons.
fn custom_answer(action: &serde_json::Value) -> Result<serde_json::Value, AppError> {
    let name = action
        .get("name")
        .and_then(|n| n.as_str())
        .filter(|n| n.len() <= MAX_ACTION_NAME)
        .ok_or_else(|| {
            AppError::Invalid(format!(
                "an answer is an action with a name of at most {MAX_ACTION_NAME} bytes"
            ))
        })?;
    let context = match action.get("context") {
        None => serde_json::json!({}),
        Some(c) if c.is_object() => c.clone(),
        Some(_) => return Err(AppError::Invalid("an answer's context is an object".into())),
    };
    let mut answer = serde_json::json!({"name": name, "context": context});
    match action.get("sourceComponentId") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::String(id)) => answer["sourceComponentId"] = id.as_str().into(),
        Some(_) => {
            return Err(AppError::Invalid(
                "an answer's source component is an id".into(),
            ))
        }
    }
    if answer.to_string().len() > MAX_UI_MESSAGE {
        return Err(AppError::Invalid(format!(
            "an answer is at most {MAX_UI_MESSAGE} bytes"
        )));
    }
    Ok(answer)
}

/// The user's answer to an ask ([`App::answer_ask`]), by its kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// To an approval card.
    Approval(ApprovalAnswer),
    /// To a picker card: allows its items `ids` for `scope`, one grant each
    /// ([`crate::broker::ApprovalChannel::answer_picked`]).
    Picked { scope: GrantScope, ids: Vec<String> },
    /// To a dialog: the tapped component's A2UI action, or `None` to dismiss it.
    Dialog(Option<serde_json::Value>),
    /// To a review: whether to apply it, and the digest of the card the user saw ([`UiReview::card_digest`]).
    ///
    /// [`UiReview::card_digest`]: crate::ui::api::types::UiReview::card_digest
    Review { accept: bool, card_digest: String },
}

/// Why an answer to a dialog that is not the one shown is refused.
pub const NOT_SHOWING: &str = "That dialog is not showing any more";

/// The slot, extension and key of slot surface key `key` (`slot:<slot>:<ext>:<key>`, the
/// extension and key each 1 to 64 of `[A-Za-z0-9_-]`); `None` for any other key.
fn parse_slot_key(key: &str) -> Option<(SlotName, &str, &str)> {
    let rest = key.strip_prefix(SLOT_KEY_PREFIX)?;
    let mut parts = rest.split(':');
    let (slot, ext, key) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let slot = slot.parse::<SlotName>().ok()?;
    crate::surfaces::check_key("extension", ext).ok()?;
    crate::surfaces::check_key("slot key", key).ok()?;
    Some((slot, ext, key))
}

/// A surface id (`^[A-Za-z0-9_-]{1,64}$`), `tool:` and 1 to [`MAX_TOOL_KEY`] bytes without
/// control characters (P6: a tool item's key), or a slot surface's key ([`parse_slot_key`]);
/// else [`AppError::Invalid`].
fn check_surface_key(key: &str) -> Result<(), AppError> {
    if key.starts_with(CUSTOM_KEY_PREFIX) {
        return match parse_custom_key(key) {
            Some(_) => Ok(()),
            None => Err(AppError::Invalid(
                "a custom input's key is custom:<run id>:<n>".into(),
            )),
        };
    }
    if key.starts_with(SLOT_KEY_PREFIX) {
        return match parse_slot_key(key) {
            Some(_) => Ok(()),
            None => Err(AppError::Invalid(
                "a slot surface's key is slot:<slot>:<extension>:<key>".into(),
            )),
        };
    }
    match key.strip_prefix(TOOL_KEY_PREFIX) {
        Some(k) if (1..=MAX_TOOL_KEY).contains(&k.len()) && !k.chars().any(char::is_control) => {
            Ok(())
        }
        Some(_) => Err(AppError::Invalid(format!(
            "a tool view's surface key is tool: and 1 to {MAX_TOOL_KEY} bytes"
        ))),
        None => crate::surfaces::check_key("surface key", key).map_err(AppError::from),
    }
}

/// `json` as a renderer message [`App::submit_ui_message`] passes on (see there), else
/// [`AppError::Invalid`].
fn check_ui_message(json: &str, surface_key: &str) -> Result<serde_json::Value, AppError> {
    let invalid = |m: &str| Err(AppError::Invalid(format!("a surface message {m}")));
    if json.len() > MAX_UI_MESSAGE {
        return invalid(&format!("is at most {MAX_UI_MESSAGE} bytes"));
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return invalid("is JSON");
    };
    let Some(o) = v.as_object() else {
        return invalid("is a JSON object");
    };
    if o.get("version").and_then(|v| v.as_str()) != Some("1.0") {
        return invalid("has version 1.0");
    }
    match (o.len(), o.get("action"), o.get("error")) {
        (2, Some(a), None) => {
            let name_ok = a
                .get("name")
                .and_then(|n| n.as_str())
                .is_some_and(|n| n.len() <= MAX_ACTION_NAME);
            if !name_ok {
                return invalid(&format!(
                    "action has a name of at most {MAX_ACTION_NAME} bytes"
                ));
            }
            if !a.get("context").is_some_and(|c| c.is_object()) {
                return invalid("action has an object context");
            }
            let own = a.get("surfaceId").and_then(|s| s.as_str()) == Some(surface_key);
            if !surface_key.starts_with(TOOL_KEY_PREFIX) && !own {
                return invalid("action names the surface it comes from");
            }
        }
        (2, None, Some(e)) if e.is_object() => {}
        _ => return invalid("is one action or one error"),
    }
    Ok(v)
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// An extension store error for the UI: a refusal or an unknown id is `Invalid`.
fn ext_error(e: ExtError) -> AppError {
    match e {
        ExtError::Invalid(why) => AppError::Invalid(why),
        e @ ExtError::NotFound(_) => AppError::Invalid(e.to_string()),
        e => AppError::Agent(AgentError::Extension(e)),
    }
}

/// [`crate::agent::Agent::activate`]'s error for the UI: a version that failed to load is
/// `Failed` with the reason (Rust's text, card-safe).
fn activation_error(e: AgentError) -> AppError {
    match e {
        AgentError::Extension(ExtError::Invalid(why)) => AppError::Failed(why),
        AgentError::Extension(e) => ext_error(e),
        e => AppError::Agent(e),
    }
}

/// The version of extension `name` that is on.
fn active_version(agent: &Agent, name: &str) -> Result<Option<String>, AppError> {
    let active = agent.extensions().active().map_err(ext_error)?;
    Ok(active
        .into_iter()
        .find(|v| v.name == name)
        .map(|v| v.version))
}

/// The card of `review`, once it has one; `None`, logged, if its stored card does not parse.
fn review_view(review: &Review, secrets: &SavedSecrets) -> Option<UiReview> {
    fn card<T: serde::de::DeserializeOwned>(review: &Review) -> Option<T> {
        match serde_json::from_str(review.card_json.as_deref()?) {
            Ok(c) => Some(c),
            Err(e) => {
                log::error!(target: LOG, "review {}: card unreadable: {e}", review.id);
                None
            }
        }
    }
    if review.state == State::Preparing {
        return None;
    }
    Some(if review.kind == SOURCE_KIND {
        let card: crate::jsbuild::SourceCard = card(review)?;
        let secret_lines = secrets.lines(&card.secrets);
        crate::ui::review::source_card(review, card, secret_lines)
    } else {
        let card: ProposalCard = card(review)?;
        // It is built again after the start.
        if card.diff_digest.is_empty() {
            return None;
        }
        let secret_lines = secrets.lines(&card.secrets);
        crate::ui::review::extension_card(review, card, secret_lines)
    })
}

/// What the cards' secret lines depend on: the bindings of the saved values and the labels PiDroid's fields show.
struct SavedSecrets {
    bindings: Vec<SecretBinding>,
    offered: Vec<crate::ext::secrets::DeclaredSecret>,
}

impl SavedSecrets {
    /// The lines of each of `entries` as a card shows them.
    fn lines(&self, entries: &[crate::ext::secrets::SecretCardEntry]) -> Vec<Vec<String>> {
        entries
            .iter()
            .map(|e| {
                let name = &e.decl.name;
                e.lines(
                    self.bindings.iter().find(|b| &b.name == name),
                    self.offered
                        .iter()
                        .find(|s| &s.decl.name == name)
                        .map(|s| s.decl.label.as_str()),
                )
            })
            .collect()
    }
}

/// Whether `name`, one of the names of `versions`, is off because it was written for an older
/// PiDroid ([`crate::ext::proposal::editable`]).
fn needs_update(versions: &[ExtensionVersion], name: &str) -> bool {
    let own: Vec<_> = versions
        .iter()
        .filter(|v| v.name == name)
        .cloned()
        .collect();
    !own.iter().any(|v| v.active) && crate::ext::proposal::editable(own).is_some()
}

/// `versions` (by name, then install order) grouped by name.
fn extension_views(
    versions: &[ExtensionVersion],
    wraps: impl Fn(&str) -> Vec<String>,
) -> Vec<UiExtension> {
    let mut out: Vec<UiExtension> = Vec::new();
    for v in versions {
        if out.last().is_none_or(|e| e.name != v.name) {
            out.push(UiExtension {
                name: v.name.clone(),
                active: None,
                versions: Vec::new(),
                wraps: wraps(&v.name),
                needs_update: needs_update(versions, &v.name),
            });
        }
        let e = out.last_mut().expect("pushed above");
        if v.active {
            e.active = Some(v.version.clone());
        }
        e.versions.push(UiExtensionVersion {
            version: v.version.clone(),
            digest12: v.digest.chars().take(12).collect(),
            installed_ms: to_i64(v.installed_ms),
            load_error: v.load_error.clone(),
            bundled: v.bundled,
        });
    }
    out
}

impl App {
    /// The Inbox: pending approvals and notices while the agent runs; empty otherwise.
    pub fn watch_inbox(&self) -> watch::Receiver<Arc<UiInbox>> {
        self.inbox.subscribe()
    }

    /// The transient messages extension runs send from now on, for any conversation and across
    /// agent restarts (every agent this app starts shares one hub, [`AgentConfig::run_notices`]).
    ///
    /// [`AgentConfig::run_notices`]: crate::agent::AgentConfig::run_notices
    pub fn watch_run_notices(&self) -> tokio::sync::broadcast::Receiver<UiRunNotice> {
        self.cfg.agent.run_notices.subscribe()
    }

    /// A watcher of [`App::watch_run_notices`] could not hand `notice` on
    /// ([`crate::ui_runs::RunNotices::hand_back`]).
    pub(crate) fn hand_back_run_notices(
        &self,
        notice: UiRunNotice,
        rx: tokio::sync::broadcast::Receiver<UiRunNotice>,
    ) {
        self.cfg.agent.run_notices.hand_back(notice, rx);
    }

    /// Takes the user's answer to ask `id` ([`crate::asks`]) of the answer's kind (trusted UI only: no host function
    /// reaches this), and carries it out. Each kind's own module checks its terms, and refuses in its words an ask
    /// that does not wait.
    ///
    /// - An approval: the answer is delivered to its parked call. A second one is
    ///   [`crate::broker::BrokerError::AlreadyAnswered`] (the UI treats it as done). A surface link's (task
    ///   `ui-open:…`, [`App::open_link`]) is never delivered to the runtime: on allow the link opens here (the
    ///   answer's lease or grant covers it), and a device error comes back as [`AppError::Failed`] once the answer is
    ///   recorded.
    /// - A dialog: the run wakes and goes on. Only the one its conversation shows takes an answer; any other is
    ///   [`AppError::Invalid`] with [`NOT_SHOWING`].
    /// - A review: see [`App::answer_review_in`].
    ///
    /// An agent closed while it waited on the user ([`crate::app`] "Waiting on the user") is
    /// reopened first, and resumed once the answer is recorded, so the call it answers runs
    /// (or reruns) at once.
    pub async fn answer_ask(&self, id: &str, answer: Answer) -> Result<(), AppError> {
        let (slot, reopened) = self.slot_reopened().await;
        let mut stale = None;
        let res = match answer {
            Answer::Approval(answer) => self.answer_approval_in(&slot, id, answer).await,
            Answer::Picked { scope, ids } => self.answer_picked_in(&slot, id, scope, &ids).await,
            Answer::Dialog(action) => self.answer_dialog_in(&slot, id, action).await,
            Answer::Review {
                accept,
                card_digest,
            } => self
                .answer_review_in(&slot, id, accept, &card_digest)
                .map(|card| stale = card),
        };
        drop(slot);
        if reopened {
            if let Some(app) = self.me.upgrade() {
                app.wake();
            }
        }
        match stale {
            Some(card) => card.refuse().await,
            None => res,
        }
    }

    async fn answer_picked_in(
        &self,
        slot: &Option<Agent>,
        id: &str,
        scope: GrantScope,
        ids: &[String],
    ) -> Result<(), AppError> {
        Ok(self
            .running(slot)?
            .approvals()
            .answer_picked(&ApprovalId(id.to_owned()), scope, ids)
            .await?)
    }

    async fn answer_dialog_in(
        &self,
        slot: &Option<Agent>,
        id: &str,
        action: Option<serde_json::Value>,
    ) -> Result<(), AppError> {
        let not_showing = || AppError::Invalid(NOT_SHOWING.into());
        let (run, n) = crate::asks::parse_dialog_id(id)
            .filter(|(run, n)| valid_run_id(run) && *n > 0)
            .ok_or_else(not_showing)?;
        let answer = action.as_ref().map(custom_answer).transpose()?;
        let agent = self.running(slot)?;
        let taken = {
            let _shown = Answering::new(self, agent, id);
            agent.answer_custom_input(run, n, answer.as_ref()).await?
        };
        if taken {
            Ok(())
        } else {
            Err(not_showing())
        }
    }

    async fn answer_approval_in(
        &self,
        slot: &Option<Agent>,
        id: &str,
        answer: ApprovalAnswer,
    ) -> Result<(), AppError> {
        let agent = self.running(slot)?;
        let id = ApprovalId(id.to_owned());
        let link = agent
            .approvals()
            .pending()?
            .into_iter()
            .find(|p| p.id == id && p.task_id.starts_with(UI_OPEN_PREFIX));
        let Some(link) = link else {
            return Ok(agent.approvals().answer(&id, answer).await?);
        };
        let broker = agent.broker();
        let answered = broker.answer(&id, answer)?;
        broker.mark_delivered(&id)?;
        let task = answered.task_id;
        let opened = if answered.allow {
            // The gate opens the `Once` lease (ruling O9); the host call is then authorized
            // under it, as for a tool call.
            match broker.gate(
                &task,
                None,
                None,
                LINK_TOOL,
                std::slice::from_ref(&link.request),
                None,
            )? {
                GateVerdict::Allow { lease } => {
                    let res = broker
                        .authorize(&link.request, None, Some(&lease))
                        .map_err(|e| AppError::Invalid(e.to_string()));
                    match res {
                        Ok(_) => open_on_device(agent, &link.request).await,
                        Err(e) => Err(e),
                    }
                }
                _ => Ok(()),
            }
        } else {
            Ok(())
        };
        broker.cancel_task(&task)?;
        let mut outstanding = self.ui_open.lock().unwrap_or_else(|e| e.into_inner());
        if outstanding.as_deref() == Some(task.as_str()) {
            *outstanding = None;
        }
        opened
    }

    /// Stages surface media `src` (an absolute VFS path, an `http(s)` URL or a `data:` URL) as
    /// a file in the app cache ([`crate::media::stage`]): never asks; a refusal is
    /// [`AppError::Refused`] with the capability, after the usual `CapabilityRequired` notice.
    pub async fn media(&self, src: &str, kind: MediaKind) -> Result<UiMedia, AppError> {
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let staged = crate::media::stage(agent, src, kind)
            .await
            .map_err(|e| match e {
                MediaError::Refused(capability) => AppError::Refused(capability),
                MediaError::TooLarge => AppError::LimitExceeded("too large to show".into()),
                MediaError::WrongType(why) => AppError::Invalid(why),
                MediaError::Failed(why) => AppError::Failed(why),
            })?;
        Ok(UiMedia {
            path: staged.path.to_string_lossy().into_owned(),
            mime: staged.mime,
        })
    }

    /// Opens `url` (any absolute URI of at most 8 KiB, card-safe; G2) from a surface's
    /// `openUrl` or a tapped message link, in its [`normal_form`], through `call /device/open`
    /// with no lease: `opened` when a grant allows it (the device opened it), `denied` when one
    /// denies it, otherwise `ask` with a pending approval (task `ui-open:<16 hex>`, tool
    /// `openUrl`) that the shell shows at once. One is outstanding at most: a new ask cancels the
    /// old one. [`App::answer_ask`] opens it.
    pub async fn open_link(&self, url: &str) -> Result<UiOpenLink, AppError> {
        let req = Request::device(
            "/device/open",
            serde_json::json!({ "op": "open", "url": normal_form(url) }),
        )
        .map_err(|e| AppError::Invalid(e.0))?;
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let broker = agent.broker();
        let status = |s: &str, id: Option<String>| UiOpenLink {
            status: s.into(),
            approval_id: id,
        };
        match broker.check(&req, None) {
            Mode::Allow => {
                broker
                    .authorize(&req, None, None)
                    .map_err(|e| AppError::Invalid(e.to_string()))?;
                open_on_device(agent, &req).await?;
                return Ok(status("opened", None));
            }
            Mode::Deny => return Ok(status("denied", None)),
            Mode::Ask => {}
        }
        let task = format!("{UI_OPEN_PREFIX}{}", &request_id()?["ui_".len()..]);
        let previous = self
            .ui_open
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(task.clone());
        if let Some(old) = previous {
            broker.cancel_task(&old)?;
        }
        match broker.gate(
            &task,
            None,
            None,
            LINK_TOOL,
            std::slice::from_ref(&req),
            None,
        )? {
            GateVerdict::Ask { approval_id } => Ok(status("ask", Some(approval_id.0))),
            GateVerdict::Deny { .. } | GateVerdict::Changed => Ok(status("denied", None)),
            GateVerdict::Required { capability } => Err(AppError::LimitExceeded(format!(
                "too many approvals are waiting; {capability} was not asked"
            ))),
            // Allowed meanwhile.
            GateVerdict::Allow { .. } => {
                let res = open_on_device(agent, &req).await;
                broker.cancel_task(&task)?;
                res.map(|()| status("opened", None))
            }
        }
    }

    /// Dismisses Inbox notice `id`.
    pub async fn dismiss_notice(&self, id: i64) -> Result<(), AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.dismiss_notice(id)?)
    }

    /// Grants a `CapabilityRequired` notice's request (read from the stored notice) for
    /// `scope` and dismisses the notice, in one transaction: for `fs`, the refused path and
    /// below; otherwise its family root (ruling 1c-R13). Returns the grant's id. `Invalid`:
    /// `Once` (only an approval mints a lease), or `conversation` or `1h` (a notice is of no thread), a
    /// notice that is gone (answered already) or of another kind, or a request denied now.
    pub async fn grant_from_notice(&self, id: i64, scope: GrantScope) -> Result<i64, AppError> {
        if scope != GrantScope::Always {
            return Err(AppError::Invalid("a notice grant is always".into()));
        }
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        match agent.grants().broker.grant_from_notice(id, scope)? {
            NoticeGrant::Granted(grant) => Ok(grant),
            NoticeGrant::Refused(why) => Err(AppError::Invalid(why)),
        }
    }

    /// The grants in force (consumed and expired ones left out), oldest first; a `net:` allow
    /// names the saved keys on the origins it covers, from the bindings in force now (C22).
    pub async fn grants(&self) -> Result<Vec<UiGrant>, AppError> {
        let now = self.cfg.agent.clock.now_ms();
        let offset = self.cfg.agent.clock.local_offset_secs(now);
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let grants = agent.grants().list()?;
        let bindings = agent.secret_bindings();
        Ok(grants
            .iter()
            .filter(|g| !g.consumed && g.expires_ms.is_none_or(|e| e > now))
            .map(|g| grant_view(g, &bindings, now, offset))
            .collect())
    }

    /// Removes grant `id` (an unknown id: nothing happens).
    pub async fn revoke_grant(&self, id: i64) -> Result<(), AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.grants().revoke(id)?)
    }

    /// Removes every grant kept to thread `thread` (P25), each audited; a thread
    /// with none: nothing happens. `invalid` for a `thread` that is not a conversation id.
    pub async fn revoke_thread_grants(&self, thread: &str) -> Result<(), AppError> {
        if !crate::ui::conversation::valid_conversation_id(thread) {
            return Err(AppError::Invalid(format!(
                "{:?} is not a conversation id",
                thread.chars().take(40).collect::<String>()
            )));
        }
        let slot = self.slot().await;
        self.running(&slot)?.grants().revoke_thread(thread)?;
        Ok(())
    }

    /// The newest `limit` (at most [`MAX_ACTIVITY`]) audit rows older than row `before`
    /// (all rows if `None`), newest first. Their
    /// `detail_json` holds values the runtime influenced (extension names, origins, paths):
    /// the UI renders it as untrusted plain text.
    pub async fn activity(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<UiAudit>, AppError> {
        let slot = self.slot().await;
        let rows = self
            .running(&slot)?
            .audit_page(before, limit.min(MAX_ACTIVITY))?;
        Ok(rows
            .into_iter()
            .map(|r| UiAudit {
                id: r.id,
                at_ms: to_i64(r.at_ms),
                kind: r.kind,
                detail_json: r.detail.to_string(),
            })
            .collect())
    }

    /// Today's model use, its limits and the session's spend. `usage_json` comes from the
    /// runtime (`harness.usage()`, model and tool names included): the UI renders it as
    /// untrusted plain text, never as Markdown or a link.
    /// With no agent running (paused, say), it reads the saved limits and
    /// today's counts from the data dir, with `usage_json` `{}`.
    pub async fn budget(&self) -> Result<UiBudget, AppError> {
        let (status, usage) = {
            let slot = self.slot().await;
            match slot.as_ref() {
                Some(agent) => (agent.budget().status(), agent.usage().await?.to_string()),
                None => {
                    drop(slot);
                    (self.stored_budget_status().await?, "{}".to_owned())
                }
            }
        };
        Ok(UiBudget {
            day: status.day,
            requests: to_i64(status.requests),
            bytes: to_i64(status.bytes),
            limit_requests: status.limits.daily_requests.map(to_i64),
            limit_bytes: status.limits.daily_bytes.map(to_i64),
            budget_line: budget_line(&status.limits),
            usage_json: usage,
        })
    }

    /// The Copy line for the saved daily limits ([`budget_line`]): what they stop, and that they
    /// are no limit in money. [`Self::budget`] carries it as `UiBudget::budget_line`.
    /// Works with no agent running, as [`Self::budget`] does.
    pub async fn budget_line(&self) -> Result<String, AppError> {
        {
            let slot = self.slot().await;
            if let Some(agent) = slot.as_ref() {
                return Ok(budget_line(&agent.budget().status().limits));
            }
        }
        Ok(budget_line(&self.stored_budget_status().await?.limits))
    }

    /// The budget status from the data dir: the running agent's if one booted meanwhile, else
    /// read from the policy store, opened offline under the boot lock as sign-in does.
    async fn stored_budget_status(&self) -> Result<BudgetStatus, AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        if let Some(agent) = slot.as_ref() {
            return Ok(agent.budget().status());
        }
        let keys = McpKeys::of(None, &self.cfg.agent)?;
        Ok(ModelBudget::new(keys.policy().clone(), self.cfg.agent.clock.clone()).status())
    }

    /// Sets the daily model limits (`None`: no limit); they apply from the next request.
    pub async fn set_budget_limits(
        &self,
        requests: Option<u64>,
        bytes: Option<u64>,
    ) -> Result<(), AppError> {
        let slot = self.slot().await;
        self.running(&slot)?.budget().set_limits(BudgetLimits {
            daily_requests: requests,
            daily_bytes: bytes,
        })?;
        Ok(())
    }

    /// The sealed secrets' bindings, by name. Never their values. `header` lists the binding's
    /// slot headers, comma-separated.
    pub async fn secrets(&self) -> Result<Vec<UiSecret>, AppError> {
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let list = agent
            .secrets()
            .list()
            .map_err(crate::agent::AgentError::from)?;
        let reg = agent.registry()?;
        Ok(list
            .into_iter()
            .map(|(b, _)| UiSecret {
                provider: b
                    .name
                    .strip_prefix(crate::providers::PROVIDER_SECRET_PREFIX)
                    .filter(|_| is_provider_secret(&b.name))
                    .map(|id| {
                        reg.name(id)
                            .unwrap_or_else(|| crate::mcp::config::shown(id).to_string())
                    }),
                header: {
                    let mut headers: Vec<&str> = Vec::new();
                    for a in &b.auths {
                        if !headers.iter().any(|h| h.eq_ignore_ascii_case(&a.header)) {
                            headers.push(a.header.as_str());
                        }
                    }
                    headers.join(", ")
                },
                name: b.name,
                origin_paths: b
                    .origins
                    .iter()
                    .map(|o| {
                        url::Url::parse(o)
                            .ok()
                            .and_then(|u| crate::broker::path::net_origin(&u).ok())
                            .map(|p| p.as_str().to_owned())
                            .unwrap_or_default()
                    })
                    .collect(),
                origins: b.origins,
            })
            .collect())
    }

    /// Removes secret `name`; egress stops using it from its next hop. A provider's credential
    /// (`provider-<id>`) that Settings → Providers lists is refused (`provider_key`): that page
    /// removes it ([`App::remove_provider_credential`]). One it does not list (its extension
    /// was deleted) is removed here.
    pub async fn remove_secret(&self, name: &str) -> Result<(), AppError> {
        if let Some(id) = name
            .strip_prefix(crate::providers::PROVIDER_SECRET_PREFIX)
            .filter(|_| is_provider_secret(name))
        {
            if self.providers().await?.iter().any(|p| p.id == id) {
                return Err(crate::ui::providers::provider_key_refusal(id));
            }
            return self.remove_provider_credential(id).await;
        }
        {
            let slot = self.slot().await;
            self.running(&slot)?
                .secrets()
                .remove(name)
                .map_err(crate::agent::AgentError::from)?;
        }
        // An MCP server's token (`mcp-<name>`): Settings → MCP servers shows it needed now.
        if name.starts_with("mcp-") {
            if let Err(e) = self.mcp_servers().await {
                log::warn!(target: LOG, "republishing the MCP servers: {e}");
            }
        }
        Ok(())
    }

    /// The secrets built-ins and the extensions that are on declare, each with whether a value is saved. Never a
    /// value. Works whether or not the agent runs.
    pub async fn declared_secrets(&self) -> Result<Vec<UiDeclaredSecret>, AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let saved = keys.list()?;
        Ok(keys
            .declared_secrets()
            .into_iter()
            .map(|s| {
                let binding = saved.iter().map(|(b, _)| b).find(|b| b.name == s.decl.name);
                UiDeclaredSecret {
                    hosts: crate::ext::secrets::hosts(&s.decl.origins),
                    saved: binding.is_some(),
                    saved_note: binding.and_then(|b| s.decl.stale_note(b)),
                    name: s.decl.name,
                    label: s.decl.label,
                    hint: s.decl.hint,
                    origins: s.decl.origins,
                    used_by: s.used_by,
                    builtin: s.builtin,
                }
            })
            .collect())
    }

    /// Seals `value` as the declared secret `name`, bound as its declaration says: Rust builds the binding, and
    /// `origins` (what the page showed) is only a check that the declaration is still the one the user read. The
    /// extension's code sends the placeholder and egress swaps the value in; JS never holds it. Works whether or not
    /// the agent runs. Refused (the text never holds the value) when nothing declares `name`, the destinations
    /// differ, or the value is empty, over 8 KiB or not visible ASCII.
    pub async fn set_declared_secret(
        &self,
        name: &str,
        value: &str,
        origins: &[String],
    ) -> Result<(), AppError> {
        crate::mcp::config::check_token(value)?;
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let declared = keys
            .declared_secrets()
            .into_iter()
            .find(|s| s.decl.name == name)
            .ok_or_else(|| AppError::Invalid("No extension asks for this secret now.".into()))?;
        if declared.decl.origins != origins {
            return Err(AppError::Invalid(
                "Where this secret is sent has changed. Check it and save again.".into(),
            ));
        }
        keys.set_token(declared.decl.binding(), value, false)
    }

    /// The user's standing instructions (`<data>/config/instructions.md`); `""` when none are
    /// set. Works whether or not the agent runs.
    pub async fn instructions(&self) -> Result<String, AppError> {
        let root = self.cfg.agent.data_dir.clone();
        tokio::task::spawn_blocking(move || read_instructions(&root))
            .await
            .map_err(|e| AppError::Io(format!("reading the instructions: {e}")))?
            .map_err(|e| AppError::Io(format!("reading the instructions: {e}")))
    }

    /// Replaces the user's standing instructions with `text`, atomically (F1: only this trusted
    /// path writes them; the runtime reads them on its next request). Over
    /// [`MAX_INSTRUCTIONS_BYTES`] (32 KiB of UTF-8) is [`AppError::Invalid`] and changes
    /// nothing. Works whether or not the agent runs.
    pub async fn set_instructions(&self, text: &str) -> Result<(), AppError> {
        if text.len() > MAX_INSTRUCTIONS_BYTES {
            return Err(AppError::Invalid(format!(
                "the instructions are {} bytes, over the 32 KiB cap",
                text.len()
            )));
        }
        let root = self.cfg.agent.data_dir.clone();
        let text = text.to_owned();
        tokio::task::spawn_blocking(move || write_instructions(&root, &text))
            .await
            .map_err(|e| AppError::Io(format!("saving the instructions: {e}")))?
            .map_err(|e| AppError::Io(format!("saving the instructions: {e}")))
    }

    /// Whether a copy of the conversations from before a Pi Durable update exists
    /// ([`crate::backup::preupdate_copy`]): Settings → Backup shows "Restore the copy from
    /// before the update" only then.
    pub fn has_preupdate_copy(&self) -> bool {
        crate::backup::preupdate_copy(&self.cfg.agent.data_dir).is_some()
    }

    /// Settings → Backup → "Restore the copy from before the update" (trusted UI only; no host
    /// function reaches this, R3): closes the agent ([`App::shutdown`]), puts the pre-update
    /// copy back as `harness.db` ([`crate::backup::restore_preupdate_copy`]) and boots again
    /// ([`App::app_opened`]), which backs the restored database up again before Durable opens
    /// it, so the copy stays. Only the conversations change; settings, grants and files stay.
    /// With no copy it is [`AppError::Invalid`] and changes nothing; a close that fails leaves
    /// the data as it was.
    pub async fn restore_preupdate_copy(self: &Arc<Self>) -> Result<AppStatus, AppError> {
        if !self.has_preupdate_copy() {
            return Err(AppError::Invalid(
                "there is no copy from before the update".into(),
            ));
        }
        self.shutdown().await?;
        let root = self.cfg.agent.data_dir.clone();
        let restored =
            tokio::task::spawn_blocking(move || crate::backup::restore_preupdate_copy_in(&root))
                .await
                .map_err(|e| AppError::Io(format!("restoring the copy: {e}")))?;
        let status = self.app_opened().await;
        restored?;
        Ok(status)
    }

    /// After a switch of PiDroid's own code from Settings: a card made on the code that ran before is withdrawn. With no
    /// agent, the next start's recovery does it.
    pub(crate) async fn withdraw_stale_proposal(&self) {
        if let Some(agent) = self.agent.read().await.as_ref() {
            agent.withdraw_stale_proposal();
        }
    }

    /// The kept generations of PiDroid's own code ([`crate::jsbuild::list_generations`]), oldest first.
    pub fn js_generations(&self) -> Vec<crate::ui::api::types::UiJsGeneration> {
        let waiting = crate::jsbuild::check_waiting(&self.cfg.agent.data_dir);
        crate::jsbuild::list_generations(&self.cfg.agent.data_dir)
            .into_iter()
            .map(|g| crate::ui::api::types::UiJsGeneration {
                id: g.id as i64,
                created_ms: g.meta.created_ms as i64,
                description: g.meta.description,
                replaced: g.parked.as_deref().and_then(replaced_line),
                parked: g.parked.map(shown_reason),
                active: g.active,
                waiting: waiting == Some(g.id),
            })
            .collect()
    }

    /// What version `id` changes ([`crate::jsbuild::history::detail`]).
    pub async fn js_version(
        &self,
        id: i64,
    ) -> Result<crate::ui::api::types::UiJsVersion, AppError> {
        let id = u64::try_from(id).map_err(|_| gone())?;
        let root = self.cfg.agent.data_dir.clone();
        tokio::task::spawn_blocking(move || crate::jsbuild::history::detail(&root, id))
            .await
            .map_err(|e| AppError::Failed(e.to_string()))?
            .map(version_view)
            .map_err(AppError::Invalid)
    }

    /// Version `id`'s commits as a patch file ([`crate::jsbuild::history::patch_file`]), staged like
    /// [`App::export_markdown`]'s file for Share.
    pub async fn export_js_patch(&self, id: i64) -> Result<UiExportFile, AppError> {
        let id = u64::try_from(id).map_err(|_| gone())?;
        let Some(staging) = self.cfg.export_staging.clone() else {
            return Err(AppError::Invalid("no export staging directory".into()));
        };
        let root = self.cfg.agent.data_dir.clone();
        tokio::task::spawn_blocking(move || {
            let patch =
                crate::jsbuild::history::patch_file(&root, id).map_err(AppError::Invalid)?;
            let name = format!("PiDroid version {id}.patch");
            let path = export_md::stage(&staging, &name, &patch)?;
            Ok(UiExportFile {
                path: path.to_string_lossy().into_owned(),
                name,
                bytes: patch.len() as i64,
            })
        })
        .await
        .map_err(|e| AppError::Failed(format!("export: {e}")))?
    }

    /// Makes generation `id` the one that runs (`None`: the original code alone). With the agent running it waits for
    /// idle and restarts the runtime onto it ([`Agent::set_js_generation`]); without one only the disk changes and the
    /// next start boots it. Trusted UI only. A generation that is gone or parked is [`AppError::Invalid`].
    pub async fn set_js_generation(&self, id: Option<i64>) -> Result<(), AppError> {
        use crate::jsbuild::InstallError;
        let id = match id {
            None => None,
            Some(n) => Some(u64::try_from(n).map_err(|_| gone())?),
        };
        let out = {
            // The env owns what it needs: the read guard is dropped before the (unbounded) wait for idle, so a
            // shutdown queued for the write lock never blocks every reader behind it.
            let env = self.agent.read().await.as_ref().map(|a| a.install_env());
            match env {
                Some(env) => crate::jsbuild::set_generation(&env, id).await,
                None => {
                    // No agent: only the disk changes, and no boot may read it half way.
                    let _boot = self.boot_lock.lock().await;
                    let root = self.cfg.agent.data_dir.clone();
                    tokio::task::spawn_blocking(move || {
                        crate::jsbuild::set_generation_offline(&root, id)
                    })
                    .await
                    .unwrap_or_else(|e| Err(InstallError::Disk(e.to_string())))
                }
            }
        };
        self.withdraw_stale_proposal().await;
        out.map_err(switch_error)
    }

    /// Turns generation `id` on, set aside or not ([`crate::jsbuild::try_again`]); without an agent only the disk
    /// changes. Trusted UI only.
    pub async fn retry_js_generation(&self, id: i64) -> Result<(), AppError> {
        let id = u64::try_from(id).map_err(|_| gone())?;
        // As above: the read guard is dropped before the wait for idle.
        let mut env = self.agent.read().await.as_ref().map(|a| a.install_env());
        let mut offline = None;
        if env.is_none() {
            // No agent: only the disk changes, and no boot may read it half way. One that finished while the lock was
            // waited for takes the switch instead.
            let _boot = self.boot_lock.lock().await;
            env = self.agent.read().await.as_ref().map(|a| a.install_env());
            if env.is_none() {
                let root = self.cfg.agent.data_dir.clone();
                let done = tokio::task::spawn_blocking(move || {
                    crate::jsbuild::try_again_offline(&root, id)
                });
                offline =
                    Some(done.await.unwrap_or_else(|e| {
                        Err(crate::jsbuild::InstallError::Disk(e.to_string()))
                    }));
            }
        }
        let out = match (env, offline) {
            (_, Some(out)) => out,
            (Some(env), None) => crate::jsbuild::try_again(&env, id).await,
            (None, None) => unreachable!("one of the two ran"),
        };
        self.withdraw_stale_proposal().await;
        out.map_err(switch_error)
    }

    /// Makes `version` the active version of installed extension `name`, hot (a rollback or an
    /// enable), or with `None` turns `name` off: its tools are gone from the next model request.
    /// Trusted UI only, and audited. A version that fails to load is [`AppError::Failed`] and
    /// the active version stays.
    ///
    /// Turning on a version that lacks packages downloads them first, holding no agent slot; a package that cannot be
    /// downloaded is [`AppError::Failed`]. When another change of what is on for the name comes in during the download,
    /// that one stands and nothing is turned on.
    pub async fn set_extension_active(
        &self,
        name: String,
        version: Option<String>,
    ) -> Result<(), AppError> {
        let before = match &version {
            Some(v) => self.download_lacking(&name, v).await?,
            None => None,
        };
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let Some(version) = version else {
            return agent.deactivate(&name).await.map_err(activation_error);
        };
        let held = agent.hold_versions().await;
        if let Some(before) = before {
            if before != active_version(agent, &name)? {
                return Ok(());
            }
        }
        let activated = agent.activate_held(&held, &name, &version).await;
        drop(held);
        agent.activated().await;
        activated.map_err(activation_error)
    }

    /// Downloads the packages `version` of `name` lacks. When there were some: which version of the name was on before.
    async fn download_lacking(
        &self,
        name: &str,
        version: &str,
    ) -> Result<Option<Option<String>>, AppError> {
        let (deps, lacking, before, run, _awake) = {
            let slot = self.slot().await;
            let agent = self.running(&slot)?;
            let lacking = agent
                .lacking_packages(name, version)
                .await
                .map_err(activation_error)?;
            if lacking.is_empty() {
                return Ok(None);
            }
            let deps = agent.install_deps().await.map_err(activation_error)?;
            let before = active_version(agent, name)?;
            // Listed while the slot is still held, so a shutdown ends it.
            let run = self.installs.start_turn_on();
            (deps, lacking, before, run, self.cfg.agent.awake.hold())
        };
        let downloaded = download(&deps, &lacking, &run.stop).await;
        // Nothing of the agent is held once the run is gone.
        drop(deps);
        drop(run);
        downloaded.map_err(AppError::Failed)?;
        Ok(Some(before))
    }

    /// Deletes `version` of extension `name`, or with `None` every version
    /// ([`Agent::delete_extension`]). Trusted UI only, and audited.
    pub async fn delete_extension(
        &self,
        name: String,
        version: Option<String>,
    ) -> Result<(), AppError> {
        let slot = self.slot().await;
        self.running(&slot)?
            .delete_extension(&name, version.as_deref())
            .await
            .map_err(activation_error)
    }

    /// The installed extensions, by name, each with its versions in install order.
    pub async fn extensions(&self) -> Result<Vec<UiExtension>, AppError> {
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        let store = agent.extensions().clone();
        let versions = tokio::task::spawn_blocking(move || store.all_versions())
            .await
            .map_err(|e| AppError::Failed(format!("reading the extensions: {e}")))?
            .map_err(ext_error)?;
        Ok(extension_views(&versions, |n| agent.extension_wraps(n)))
    }

    /// The installed extensions ([`App::extensions`]), then each change while the agent runs.
    /// The list is also sent again when the commands ([`App::commands`]) change.
    pub fn watch_extensions(&self) -> watch::Receiver<Arc<Vec<UiExtension>>> {
        self.installed.subscribe()
    }

    /// The skills for Settings → Skills (plan 2d): the `skills` built-in's last index merged
    /// with the review record, then each change. The list stays while the agent is stopped.
    pub fn watch_skills(&self) -> watch::Receiver<Arc<Vec<UiSkill>>> {
        self.skills.subscribe()
    }

    /// The skills now ([`App::watch_skills`]'s current list).
    pub async fn skills(&self) -> Result<Vec<UiSkill>, AppError> {
        Ok((**self.skills.borrow()).clone())
    }

    /// The skills the built-in found but does not list, each `<path>: <why>` (untrusted plain
    /// text), then each change. The list stays while the agent is stopped.
    pub fn watch_skill_problems(&self) -> watch::Receiver<Arc<Vec<String>>> {
        self.skill_problems.subscribe()
    }

    /// The running agent's skills ([`crate::agent::Agent::skills`]).
    pub(super) async fn running_skills(&self) -> Result<Arc<crate::skills::Skills>, AppError> {
        let slot = self.slot().await;
        Ok(self.running(&slot)?.skills().clone())
    }

    /// Runs `f` on the running agent's skills on a blocking thread; a refusal is the
    /// [`crate::skills::SkillsError`] itself (its text is the user's). With `refresh`, the
    /// `skills` built-in then pushes Settings' rows again ([`crate::agent::Agent::skills_changed`]).
    async fn on_skills<T: Send + 'static>(
        &self,
        refresh: bool,
        f: impl FnOnce(&crate::skills::Skills) -> Result<T, crate::skills::SkillsError> + Send + 'static,
    ) -> Result<T, AppError> {
        let skills = self.running_skills().await?;
        let out = tokio::task::spawn_blocking(move || f(&skills))
            .await
            .map_err(|e| AppError::Failed(format!("skills: {e}")))?
            .map_err(|e| AppError::Agent(e.into()))?;
        if refresh {
            let slot = self.slot().await;
            if let Some(agent) = slot.as_ref() {
                agent.skills_changed().await;
            }
        }
        Ok(out)
    }

    /// Stages user skill `key` (`user/<dir>`) as its files are now, for the review screen
    /// (Settings → Skills; trusted UI only). Needs a running agent.
    pub async fn review_skill(&self, key: &str) -> Result<UiSkillReview, AppError> {
        let key: SkillKey = key.parse().map_err(AppError::Invalid)?;
        self.on_skills(false, move |s| s.review(&key)).await
    }

    /// Fetches the skill at `url` (with `reference` and `folder`, both may be empty) and stages
    /// its review (Settings → Skills → Add from git; trusted UI only). Refusals are the user's
    /// text. Needs a running agent.
    pub async fn add_skill_from_git(
        &self,
        url: &str,
        reference: &str,
        folder: &str,
    ) -> Result<UiSkillFetch, AppError> {
        let input = crate::skills::source::parse_input(url, reference, folder)
            .map_err(AppError::Invalid)?;
        self.fetch_skill(input, None).await
    }

    /// Fetches user skill `key`'s recorded source again, at `reference` when given (Change
    /// version) or at the recorded one (Check for update).
    pub async fn update_skill_from_git(
        &self,
        key: &str,
        reference: Option<&str>,
    ) -> Result<UiSkillFetch, AppError> {
        let key: SkillKey = key.parse().map_err(AppError::Invalid)?;
        let source =
            self.running_skills().await?.source(&key).ok_or_else(|| {
                AppError::Invalid("That skill did not come from a git URL.".into())
            })?;
        let input = crate::skills::source::parse_input(
            &source.url,
            reference.unwrap_or(&source.reference),
            &source.folder,
        )
        .map_err(AppError::Invalid)?;
        self.fetch_skill(input, Some(key)).await
    }

    async fn fetch_skill(
        &self,
        input: crate::skills::source::SourceInput,
        updating: Option<SkillKey>,
    ) -> Result<UiSkillFetch, AppError> {
        let mut stop = self.stop_fetches.subscribe();
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        tokio::select! {
            fetched = agent.fetch_skill(input, updating) => fetched.map_err(AppError::Agent),
            _ = stop.changed() => Err(AppError::Invalid("The fetch was stopped.".into())),
        }
    }

    /// Reads the file Kotlin staged at `path` (directly inside the attachments staging
    /// directory, as [`App::import_attachment`] takes; at most
    /// [`crate::pi_package::MAX_IMPORT_PACKAGE_BYTES`] + 1 bytes are read, so a larger file is
    /// refused as over 16 MiB) as a single skill or a Pi package and stages its review, in
    /// memory ([`crate::skills::Skills::import`]). The staged file is removed whether or not it
    /// is importable, and the archive's bytes are dropped once the review is staged. Trusted UI
    /// only. Refusals are the user's text (`Not a skill: <reason>`, `Not a skill or Pi package:
    /// <reason>`, a package refusal).
    pub async fn import_skill(&self, path: &str) -> Result<UiImport, AppError> {
        let Some(staging) = self.cfg.attachments_staging.clone() else {
            return Err(AppError::Invalid("no staging directory".into()));
        };
        let src = std::path::PathBuf::from(path);
        let bytes = tokio::task::spawn_blocking(move || {
            let (file, _) = attachments::open_staged(&staging, &src)?;
            let mut bytes = Vec::new();
            let read = std::io::Read::read_to_end(
                &mut std::io::Read::take(file, crate::pi_package::MAX_IMPORT_PACKAGE_BYTES + 1),
                &mut bytes,
            );
            let _ = std::fs::remove_file(&src);
            read.map_err(|e| AppError::Io(format!("reading the archive: {e}")))?;
            Ok::<_, AppError>(bytes)
        })
        .await
        .map_err(|e| AppError::Failed(format!("import: {e}")))??;
        // Asked for after the read, which removes the staged file whether or not an agent runs.
        let skills = self.running_skills().await?;
        let review = tokio::task::spawn_blocking(move || skills.import(&bytes))
            .await
            .map_err(|e| AppError::Failed(format!("import: {e}")))?
            .map_err(|e| AppError::Agent(e.into()))?;
        Ok(match review {
            crate::skills::ImportReview::Skill(r) => UiImport {
                skill: Some(r),
                package: None,
            },
            crate::skills::ImportReview::Package(p) => UiImport {
                skill: None,
                package: Some(p),
            },
        })
    }

    /// Turn on for review `review_id` ([`crate::skills::Skills::approve_review`]): `Changed
    /// while reviewing; review again` when the files differ from the ones shown. Trusted UI
    /// only.
    pub async fn approve_skill(&self, review_id: &str) -> Result<(), AppError> {
        let id = review_id.to_owned();
        self.on_skills(true, move |s| s.approve_review(&id)).await
    }

    /// Import for package review `review_id` ([`crate::skills::Skills::approve_package`]):
    /// writes each item, never over one the user has, and returns each one's result; then
    /// Settings → Skills refreshes, as after [`App::approve_skill`]. Trusted UI only.
    pub async fn approve_package(&self, review_id: &str) -> Result<Vec<UiImportResult>, AppError> {
        let id = review_id.to_owned();
        self.on_skills(true, move |s| s.approve_package(&id)).await
    }

    /// Answers skill proposal `id` from the Inbox (plan 2d Task 6; trusted UI only, no host
    /// function reaches this): `add` writes exactly the snapshot on its card to
    /// `/files/skills/<name>`, replacing the folder there, and records it reviewed and on
    /// ([`crate::skills::Skills::answer_proposal`]); otherwise it is dropped. A proposal no
    /// longer waiting is refused.
    pub async fn answer_skill_proposal(&self, id: String, add: bool) -> Result<(), AppError> {
        self.on_skills(add, move |s| s.answer_proposal(&id, add))
            .await
    }

    /// Turns skill `key` on or off (it must have been reviewed). Trusted UI only.
    pub async fn set_skill_on(&self, key: &str, on: bool) -> Result<(), AppError> {
        let key: SkillKey = key.parse().map_err(AppError::Invalid)?;
        self.on_skills(true, move |s| s.set_on(&key, on)).await
    }

    /// Deletes user skill `key` (`user/<dir>`): its folder and its record entry. An extension's
    /// skill is not deleted (it goes away with its extension). Trusted UI only.
    pub async fn delete_skill(&self, key: &str) -> Result<(), AppError> {
        let key: SkillKey = key.parse().map_err(AppError::Invalid)?;
        self.on_skills(true, move |s| s.delete(&key)).await
    }

    /// Test-only (plan 2d F7): approves the user skill `key` (`user/<dir>`) with its files as
    /// they are now, as the review screen will, and returns their hash. Needs a running agent.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_approve_skill(&self, key: &str) -> Result<[u8; 32], AppError> {
        let key: crate::skills::SkillKey = key.parse().map_err(AppError::Invalid)?;
        let skills = {
            let slot = self.slot().await;
            self.running(&slot)?.skills().clone()
        };
        tokio::task::spawn_blocking(move || skills.debug_approve_current(&key))
            .await
            .map_err(|e| AppError::Failed(format!("approving the skill: {e}")))?
            .map_err(|e| AppError::Invalid(e.to_string()))
    }

    /// Spawns the tasks that forward a booted agent's skills view ([`App::watch_skills`]) and
    /// problems ([`App::watch_skill_problems`]); they end with that agent's
    /// [`crate::skills::Skills`].
    pub(crate) fn forward_skills(
        &self,
        rx: watch::Receiver<Arc<Vec<UiSkill>>>,
        problems: watch::Receiver<Arc<Vec<String>>>,
    ) {
        forward(self.me.clone(), rx, |a, list| {
            a.skills.send_replace(list);
        });
        forward(self.me.clone(), problems, |a, list| {
            a.skill_problems.send_replace(list);
        });
    }

    /// Spawns the task that recomputes the Inbox on every change of the running agent's
    /// approvals or notices, or of its secret bindings (a notice's key note, C22), and reloads Home on every change of its pinned surfaces
    /// ([`crate::surfaces::SurfaceStore::changes`]: pins, unpins and `pidroid:surface` data
    /// updates). It ends once the agent's broker, policy store or surface store is gone. A
    /// change of an extension run's dialog pushes the UI slots again.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_inbox(
        &self,
        mut approvals: watch::Receiver<u64>,
        mut notices: watch::Receiver<u64>,
        mut surfaces: watch::Receiver<u64>,
        mut extensions: watch::Receiver<u64>,
        mut skills: watch::Receiver<u64>,
        mut secrets: watch::Receiver<u64>,
        mut source: watch::Receiver<u64>,
        mut run_inputs: watch::Receiver<u64>,
        mut wake: watch::Receiver<WakeState>,
    ) {
        let app: Weak<App> = self.me.clone();
        tokio::spawn(async move {
            // Both at first: a change made before this task first ran is not missed.
            let (mut inbox, mut home, mut folder) = (true, true, true);
            loop {
                let Some(a) = app.upgrade() else { return };
                if inbox {
                    // The extensions' load order may have changed: it orders slot entries.
                    a.slots_tick.send_modify(|n| *n = n.wrapping_add(1));
                    approvals.borrow_and_update();
                    notices.borrow_and_update();
                    extensions.borrow_and_update();
                    skills.borrow_and_update();
                    secrets.borrow_and_update();
                    source.borrow_and_update();
                    run_inputs.borrow_and_update();
                    a.refresh_inbox().await;
                }
                if home {
                    // A pin, unpin or `pidroid:surface` data update.
                    surfaces.borrow_and_update();
                    a.reload_home();
                }
                // The source folder changes as the agent works, or at start: an item that says it is behind goes once
                // it has caught up (and its dismissal bumps `notices`).
                if folder {
                    a.drop_caught_up_notices().await;
                }
                drop(a);
                (inbox, home, folder) = (false, false, false);
                tokio::select! {
                    r = approvals.changed() => if r.is_err() { return } else { inbox = true },
                    r = notices.changed() => if r.is_err() { return } else { inbox = true },
                    r = surfaces.changed() => if r.is_err() { return } else { home = true },
                    // A proposal staged or answered, or a version's state changed.
                    r = extensions.changed() => if r.is_err() { return } else { inbox = true },
                    // A skill proposal staged or answered (plan 2d Task 6).
                    r = skills.changed() => if r.is_err() { return } else { inbox = true },
                    // A saved key added or removed: a notice's key note follows it (C22).
                    r = secrets.changed() => if r.is_err() { return } else { inbox = true },
                    // A turn ended, or a sleeping one parked.
                    r = wake.changed() => {
                        if r.is_err() { return }
                        folder = !wake.borrow_and_update().active;
                    },
                    // A source-change card shown, replaced, answered or dropped.
                    r = source.changed() => if r.is_err() { return } else { inbox = true },
                    // A dialog shown, answered or gone: the slots and the Inbox carry it.
                    r = run_inputs.changed() => if r.is_err() { return } else { inbox = true },
                }
            }
        });
    }

    /// [`Agent::drop_caught_up_notices`] on the running agent, if any. A suspended one is not reopened.
    async fn drop_caught_up_notices(&self) {
        let slot = self.agent.read().await;
        let Some(agent) = slot.as_ref() else { return };
        if let Err(e) = agent.drop_caught_up_notices().await {
            log::error!(target: LOG, "dismissing a caught-up source folder item: {e}");
        }
    }

    /// Reads the Inbox from the running agent and publishes it, telling the platform when what
    /// it notifies changed. Does nothing unless the agent runs (leaving `Running`
    /// publishes an empty Inbox, [`App::clear_inbox`]); a read error keeps the last Inbox.
    async fn refresh_inbox(&self) {
        let slot = self.agent.read().await;
        let Some(agent) = slot.as_ref() else { return };
        // Before the lock, which no await may cross.
        match agent.notices() {
            Ok(notices) => {
                for tip in notices.iter().filter_map(carried_tip) {
                    let (root, tip) = (self.cfg.agent.data_dir.clone(), tip.to_string());
                    let key = tip.clone();
                    self.changed_counts
                        .get(&key, move || {
                            crate::jsbuild::history::changed_in_update(&root, &tip)
                        })
                        .await;
                }
            }
            Err(e) => log::error!(target: LOG, "reading the Inbox: {e}"),
        }
        let mut last = self.inbox_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.status() != AppStatus::Running {
            return;
        }
        let read = agent
            .approvals()
            .pending()
            .and_then(|p| Ok((p, agent.notices()?)));
        let (pending, notices) = match read {
            Ok(r) => r,
            Err(e) => {
                log::error!(target: LOG, "reading the Inbox: {e}");
                return;
            }
        };
        let policy_db = self.cfg.agent.data_dir.join("policy").join("policy.db");
        let dialogs = match crate::ui_runs::read_dialogs_answering(&policy_db, &self.answering()) {
            Ok(dialogs) => dialogs,
            Err(e) => {
                log::error!(target: LOG, "reading the waiting dialogs: {e}");
                return;
            }
        };
        let bindings = agent.secret_bindings();
        let secrets = SavedSecrets {
            bindings: bindings.clone(),
            offered: crate::ext::secrets::current_secrets(agent.extensions()),
        };
        let Some(mut shown) = self.extension_views(agent, &secrets) else {
            return;
        };
        // Own code's one card is read each time: its proposal, not the extension store, says when it changes.
        if let Some(review) = agent.source_proposals().waiting_review() {
            shown.extend(review_view(&review, &secrets).map(|card| (review, card)));
        }
        shown.sort_by(|a, b| (a.0.created_ms, &a.0.id).cmp(&(b.0.created_ms, &b.0.id)));
        let mut waiting = alerts(&pending, &dialogs);
        waiting.extend(review_alerts(shown.iter().map(|(review, _)| review)));
        let asks = pending
            .iter()
            .map(|p| approval_ask(approval_view(p)))
            .chain(dialogs)
            .chain(shown.into_iter().map(|(_, card)| review_ask(card)))
            .collect();
        let inbox = UiInbox {
            asks,
            notices: notices
                .iter()
                .map(|n| {
                    let mut view = notice_view(n, &bindings);
                    let found = carried_tip(n).and_then(|tip| self.changed_counts.read(tip));
                    if let Some(found) = found {
                        say_changed(&mut view, found);
                    }
                    view
                })
                .collect(),
            skills: agent.skills().proposals(),
        };
        self.inbox.send_replace(Arc::new(inbox));
        self.notify(&mut last, waiting);
    }

    /// The review cards of `agent`'s extension store, and the installed list published: read again only when
    /// the store changed since the last read (an approval or notice change reuses them, since
    /// cards can be large), and after each boot ([`App::clear_inbox`] drops the cache). The
    /// list is published even when unchanged, so pages read [`App::tool_views`] again after a
    /// boot (they got the built-ins' alone while the agent was down). `None` when the reviews
    /// cannot be read.
    fn extension_views(
        &self,
        agent: &Agent,
        secrets: &SavedSecrets,
    ) -> Option<Vec<(Review, UiReview)>> {
        self.deliver_review_notes_if_any(agent);
        let store = agent.extensions();
        let address = Arc::as_ptr(store) as usize;
        let mut cache = self.proposals.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.as_ref() {
            // A card's secret lines say whether a value is saved.
            if (c.store, c.generation) == (address, store.generation())
                && c.bindings == secrets.bindings
            {
                return Some(c.cards.clone());
            }
        }
        // After a store change, cards are brought up to date with what is installed before they are read.
        Extensions { agent }.settle();
        let generation = store.generation();
        let cards: Vec<(Review, UiReview)> = match store.reviews() {
            Ok(reviews) => reviews
                .into_iter()
                .filter_map(|r| {
                    let mut card = review_view(&r, secrets)?;
                    if let Some((progress, can_stop)) = self.install_state(&r.id) {
                        card.progress = Some(progress);
                        card.can_stop = can_stop;
                    }
                    Some((r, card))
                })
                .collect(),
            Err(e) => {
                log::error!(target: LOG, "reading the reviews: {e}");
                return None;
            }
        };
        match store.all_versions() {
            Ok(versions) => {
                self.installed
                    .send_replace(Arc::new(extension_views(&versions, |n| {
                        agent.extension_wraps(n)
                    })));
            }
            Err(e) => log::error!(target: LOG, "reading the installed extensions: {e}"),
        }
        *cache = Some(ReviewCards {
            store: address,
            generation,
            bindings: secrets.bindings.clone(),
            cards: cards.clone(),
        });
        Some(cards)
    }

    fn deliver_review_notes_if_any(&self, agent: &Agent) {
        match agent.extensions().notes() {
            Ok(notes) if !notes.is_empty() => self.deliver_review_notes(),
            Ok(_) => {}
            Err(e) => log::error!(target: LOG, "reading the review notes: {e}"),
        }
    }

    /// Tells the platform what waits when that differs from `last`, the list it was told before
    /// (held in the Inbox lock). Whole alerts are compared, not only their tags: the count of
    /// further approvals changes under one tag.
    fn notify(&self, last: &mut Option<Vec<Alert>>, alerts: Vec<Alert>) {
        if last.as_ref() != Some(&alerts) {
            self.cfg.platform.asks(&alerts);
            *last = Some(alerts);
        }
    }

    /// Publishes an empty Inbox and tells the platform nothing waits (the agent left `Running`).
    pub(crate) fn clear_inbox(&self) {
        *self.proposals.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // A new agent's store may reuse the old one's address.
        *self.tool_views.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let mut last = self.inbox_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.inbox.send_if_modified(|cur| {
            let empty = **cur == UiInbox::default();
            if !empty {
                *cur = Arc::new(UiInbox::default());
            }
            !empty
        });
        self.notify(&mut last, Vec::new());
    }
}

fn approval_ask(approval: UiApproval) -> UiAsk {
    UiAsk {
        id: approval.id.clone(),
        conversation_id: approval.conversation_id.clone(),
        at_ms: Some(approval.created_ms),
        approval: Some(approval),
        dialog: None,
        review: None,
    }
}

fn review_ask(review: UiReview) -> UiAsk {
    UiAsk {
        id: review.id.clone(),
        conversation_id: review.conversation_id.clone(),
        at_ms: review.created_ms,
        approval: None,
        dialog: None,
        review: Some(review),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The button's id is kept with the answer: a name and a context can be those of two buttons.
    #[test]
    fn a_dialog_answer_keeps_the_tapped_button() {
        let tap = |id: serde_json::Value| serde_json::json!({"name": "send", "surfaceId": "s", "context": {"value": "x"}, "sourceComponentId": id});
        assert_eq!(
            custom_answer(&tap("yes".into())).unwrap(),
            serde_json::json!({"name": "send", "context": {"value": "x"}, "sourceComponentId": "yes"})
        );
        for none in [
            serde_json::json!({"name": "send"}),
            serde_json::json!({"name": "send", "sourceComponentId": null}),
        ] {
            assert_eq!(
                custom_answer(&none).unwrap(),
                serde_json::json!({"name": "send", "context": {}})
            );
        }
        assert!(custom_answer(&tap(7.into())).is_err());
        assert!(custom_answer(&tap("x".repeat(MAX_UI_MESSAGE).into())).is_err());
    }

    /// The runtime's full-list refusal is told in Rust's words; anything else is left to the
    /// other mapping.
    #[test]
    fn a_full_chat_list_is_said_in_plain_words() {
        let js = |m: &str| AgentError::Runtime(RuntimeError::Js(m.into()));
        let e = chat_list_full(js("Error: ChatListFull: no more rows"), AppError::from);
        assert!(matches!(e, AppError::ChatListFull), "{e:?}");
        assert_eq!(
            e.user_message(),
            "The chat list is full, so a new chat can't be started. Your existing chats still work."
        );
        let e = chat_list_full(js("Error: other"), AppError::from);
        assert!(matches!(e, AppError::Agent(_)), "{e:?}");
    }

    /// A custom provider and an extension provider are badged in the picker, whatever name the
    /// extension gives; a built-in is not.
    #[test]
    fn picker_badges_custom_and_extension_providers() {
        use crate::ext::{ExtOrigin, ExtProviderDecl};
        use crate::providers::custom::CustomProvider;
        use crate::providers::extension::ExtProvider;
        let ext = ExtProvider {
            decl: ExtProviderDecl {
                tool_origins: vec![],
                id: "ext-fake".into(),
                name: "OpenAI".into(),
                key_hint: None,
                key: None,
                origins: vec![ExtOrigin {
                    origin: "https://fake.example".into(),
                    path_prefix: None,
                    methods: None,
                    local_network: false,
                }],
            },
            ext: "fake".into(),
            enabled: true,
        };
        let custom = CustomProvider {
            name: "lan".into(),
            base_url: "https://llm.example/v1".into(),
            local_network: false,
            key: false,
            models: Vec::new(),
        };
        let reg = crate::providers::registry::Registry::new(vec![custom], vec![ext], Vec::new());
        assert_eq!(reg.name("ext-fake").as_deref(), Some("OpenAI"));
        assert_eq!(
            provider_badge(&reg, "ext-fake").as_deref(),
            Some("Extension")
        );
        assert_eq!(
            provider_badge(&reg, "custom-lan").as_deref(),
            Some("Custom")
        );
        assert_eq!(provider_badge(&reg, "openai"), None);
    }

    /// The agent's push sender dropping (the agent stopped) clears the live state: no busy
    /// run, streamed text or slot stays on screen.
    #[tokio::test]
    async fn live_cleared_when_agent_gone() {
        let feed = Arc::new(ConvFeed::default());
        let mut live = feed.live.subscribe();
        let push = UiPush::parse(
            r#"{"conversationId":"1","before":null,"live":{"busy":true,"streaming":"half an ans","slots":[
                {"callId":"c1","name":"read","status":"running"}],
                "agent":{"provider":"ext-fake","modelId":"m","modelName":"M",
                "thinkingLevel":"low"}}}"#,
        )
        .unwrap();
        let (tx, rx) = watch::channel(Some(Arc::new(push)));
        feed.forward(rx, feed.next_generation(), None);
        let agent = live.wait_for(|l| l.busy).await.unwrap().agent.clone();
        assert!(agent.is_some());
        drop(tx);
        let cleared = live.wait_for(|l| !l.busy).await.unwrap().clone();
        assert_eq!(
            *cleared,
            UiLive {
                agent,
                ..UiLive::default()
            }
        );
    }

    /// The model kept over an agent's end belongs to the conversation shown: a switch, or a new
    /// agent booting on another conversation, drops it.
    #[tokio::test]
    async fn kept_model_is_dropped_with_its_conversation() {
        let feed = Arc::new(ConvFeed::default());
        let mut live = feed.live.subscribe();
        let with_agent = |conv: &str| {
            let json = format!(
                r#"{{"conversationId":"{conv}","before":null,"live":{{"busy":false,"slots":[],
                "agent":{{"provider":"ext-fake","modelId":"m","modelName":"M","thinkingLevel":"low"}}}}}}"#
            );
            Arc::new(UiPush::parse(&json).unwrap())
        };
        let (tx, rx) = watch::channel(Some(with_agent("1")));
        feed.forward(rx, feed.next_generation(), None);
        live.wait_for(|l| l.agent.is_some()).await.unwrap();
        assert!(live.borrow().loaded);
        drop(tx);
        let kept = live.wait_for(|l| !l.loaded).await.unwrap().clone();
        assert!(kept.agent.is_some());
        feed.request("1");
        assert!(feed.live.borrow().agent.is_some());
        feed.request("2");
        assert_eq!(*feed.live.borrow().clone(), UiLive::default());

        feed.apply(&with_agent("2"));
        let (_tx, rx) = watch::channel(None);
        feed.forward(rx, feed.next_generation(), Some("3".into()));
        assert_eq!(feed.live.borrow().agent, None);
    }

    /// Paths and messages are the agent's: cleaned for a card, the message cut, the path a diff is asked with kept.
    #[test]
    fn version_view_cleans_paths_and_messages_and_caps_the_message() {
        use crate::jsbuild::history::{ChangeDetail, FileChange, FileStat, Moved, VersionDetail};
        let path = "runtime-js/src/a\u{202e}.ts".to_string();
        let file = FileStat {
            path: path.clone(),
            change: FileChange::Executable,
            added: 0,
            removed: 0,
            binary: false,
        };
        let view = version_view(VersionDetail {
            release: "2\u{202e}".into(),
            changes: vec![ChangeDetail {
                commit: None,
                approved: "a".into(),
                subject: "s\u{202e}".into(),
                message: format!("m\u{202e}\n{}", "x".repeat(MAX_MESSAGE_CHARS)),
                time_ms: 1,
                moved: Moved::Unreadable,
                files: vec![file.clone()],
                approved_files: Vec::new(),
                differing_files: Vec::new(),
            }],
            files: vec![file],
        });
        let change = &view.changes[0];
        assert_eq!(view.release, "2\u{fffd}");
        assert_eq!(change.subject, "s\u{fffd}");
        assert_eq!(change.moved, "unreadable");
        assert!(change.message.starts_with("m\u{fffd}\nxx"));
        assert_eq!(change.message.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(change.message.ends_with('…'));
        assert_eq!(view.files[0].shown, "runtime-js/src/a\u{fffd}.ts");
        assert_eq!(view.files[0].path, path);
        assert_eq!(view.files[0].change, "executable");
        assert!(view.files[0].run);
    }

    /// The count of what an update changed is read once per notice, off the runtime's thread.
    #[tokio::test]
    async fn changed_counts_are_computed_once_and_off_the_runtime() {
        use crate::jsbuild::history::ToCheck;
        use crate::ui::inbox::ChangedCounts;
        let counts = ChangedCounts::default();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let runtime = std::thread::current().id();
        let to_check = ToCheck {
            version: 1,
            changed: 2,
            unreadable: 0,
        };
        for _ in 0..3 {
            let calls = calls.clone();
            let got = counts
                .get("tip", move || {
                    calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    assert_ne!(std::thread::current().id(), runtime);
                    Some(to_check)
                })
                .await;
            assert_eq!(got, Some(to_check));
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn live_push(busy: bool) -> Arc<UiPush> {
        let json = format!(
            r#"{{"conversationId":"1","before":null,"live":{{"busy":{busy},"slots":[]}}}}"#
        );
        Arc::new(UiPush::parse(&json).unwrap())
    }

    /// 1c carry-over: an old agent's forwarding task ending (its sender dropped after a newer
    /// agent started forwarding) must not blank the newer agent's live state.
    #[tokio::test]
    async fn old_forward_does_not_blank_new_live() {
        let feed = Arc::new(ConvFeed::default());
        let mut live = feed.live.subscribe();
        let (tx1, rx1) = watch::channel(Some(live_push(false)));
        feed.forward(rx1, 1, None);
        let (tx2, rx2) = watch::channel(None);
        feed.forward(rx2, 2, None);
        tx2.send_replace(Some(live_push(true)));
        live.wait_for(|l| l.busy).await.unwrap();
        drop(tx1);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(feed.live.borrow().busy);
        // The current forward's end still clears it.
        drop(tx2);
        live.wait_for(|l| !l.busy).await.unwrap();
    }

    /// Pushes of another conversation are dropped while one is asked for, until it arrives.
    #[tokio::test]
    async fn request_drops_other_pushes() {
        let feed = ConvFeed::default();
        let window = |conv: &str, id: &str| {
            let json = format!(
                r#"{{"conversationId":"{conv}","before":null,"entries":[{{"id":"{id}","role":"user","text":"t{id}"}}],"live":{{"busy":true,"slots":[]}}}}"#
            );
            UiPush::parse(&json).unwrap()
        };
        feed.apply(&window("1", "10"));
        assert_eq!(feed.conversation.borrow().items.len(), 1);
        feed.request("2");
        assert!(feed.conversation.borrow().items.is_empty());
        assert_eq!(feed.conversation.borrow().conversation_id, "2");
        assert!(!feed.live.borrow().busy);
        feed.apply(&window("1", "11"));
        assert!(feed.conversation.borrow().items.is_empty());
        assert!(!feed.live.borrow().busy);
        feed.apply(&window("2", "20"));
        let c = feed.conversation.borrow().clone();
        assert_eq!((c.items.len(), c.items[0].text.as_str()), (1, "t20"));
        assert_eq!(feed.lock().shown.as_deref(), Some("2"));
        // A push the runtime sent before the switch, landing after the first of "2": dropped.
        feed.apply(&window("1", "12"));
        assert_eq!(feed.conversation.borrow().items[0].text, "t20");
        assert_eq!(feed.lock().shown.as_deref(), Some("2"));
    }

    /// Review fix I1: a push of the conversation shown, dropped while a failing open asked for
    /// another, shows once the open is withdrawn; the entries held before stay.
    #[test]
    fn failed_request_keeps_dropped_push() {
        let feed = ConvFeed::default();
        let push = |ids: &[u32], busy: bool| {
            let entries: Vec<String> = ids
                .iter()
                .map(|i| format!(r#"{{"id":"{i}","role":"user","text":"t{i}"}}"#))
                .collect();
            let json = format!(
                r#"{{"conversationId":"1","before":null,"entries":[{}],"live":{{"busy":{busy},"slots":[]}}}}"#,
                entries.join(",")
            );
            Arc::new(UiPush::parse(&json).unwrap())
        };
        feed.apply(&push(&[10], true));
        let before = feed.request("7");
        // The turn in "1" ends while "7" is asked for: dropped for now.
        let last = push(&[10, 11], false);
        feed.apply(&last);
        assert!(feed.conversation.borrow().items.is_empty());
        feed.cancel_request("7", before, Some(last));
        let c = feed.conversation.borrow().clone();
        let texts: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, ["t10", "t11"]);
        assert_eq!(c.conversation_id, "1");
        assert!(!feed.live.borrow().busy, "shown busy forever");
    }

    /// No newer push is published between reading the latest and applying it: the forwarding
    /// task could have applied the newer one first, and an older one would then replace it.
    #[test]
    fn latest_push_is_applied_before_a_newer_one_is_published() {
        let feed = Arc::new(ConvFeed::default());
        let (tx, rx) = watch::channel(Some(live_push(true)));
        let pause = || std::thread::sleep(std::time::Duration::from_millis(100));
        // Holds the apply up after it read the push.
        let held = feed.lock();
        let applying = {
            let feed = feed.clone();
            std::thread::spawn(move || feed.apply_latest(&rx))
        };
        pause();
        let publishing = std::thread::spawn(move || tx.send_replace(Some(live_push(false))));
        pause();
        assert!(!publishing.is_finished());
        drop(held);
        applying.join().unwrap();
        publishing.join().unwrap();
    }

    /// Only an `Unanswered: …` runtime error is a failed run; a refusal, or `Unanswered` inside
    /// another error's text, is not.
    #[test]
    fn run_failure_by_prefix() {
        let js = |m: &str| AppError::Agent(AgentError::Runtime(RuntimeError::Js(m.into())));
        assert_eq!(
            run_failure(&js("Error: Unanswered: model_error: Server Busy")).as_deref(),
            Some("model_error: Server Busy")
        );
        assert_eq!(
            run_failure(&js("Unanswered: faulted")).as_deref(),
            Some("faulted")
        );
        assert_eq!(run_failure(&js("Error: Busy: Unanswered: x")), None);
        assert_eq!(run_failure(&js("Error: NotFound: no conversation 7")), None);
        assert_eq!(
            run_failure(&AppError::Invalid("Unanswered: x".into())),
            None
        );
    }

    /// Only the JS error's leading text names a refusal: provider text inside another error
    /// (`Unanswered: model_error: Server Busy: …`) does not.
    #[test]
    fn retry_refusals_by_prefix() {
        assert!(js_message("Error: Busy: the conversation is busy").starts_with("Busy:"));
        assert!(js_message("Busy: x").starts_with("Busy:"));
        let other = "Error: Unanswered: model_error: Server Busy: Nothing to retry";
        assert!(!js_message(other).starts_with("Busy:"));
        assert!(!js_message(other).starts_with(NOTHING_TO_RETRY));
    }

    /// Only a leading `NotFound:` is an unlisted conversation.
    #[test]
    fn not_found_by_prefix() {
        let js = |m: &str| AgentError::Runtime(RuntimeError::Js(m.into()));
        assert!(matches!(
            not_found(js("Error: NotFound: no conversation 7")),
            AppError::Invalid(_)
        ));
        assert!(matches!(
            not_found(js("NotFound: no conversation 7")),
            AppError::Invalid(_)
        ));
        let other = "Error: Unanswered: faulted: provider said NotFound: model";
        assert!(matches!(not_found(js(other)), AppError::Agent(_)));
    }
}

/// Sends `rx`'s value, then each change, to `send` with the app, while both are there.
fn forward<T: Clone + Send + Sync + 'static>(
    app: Weak<App>,
    mut rx: watch::Receiver<T>,
    send: impl Fn(&App, T) + Send + 'static,
) {
    tokio::spawn(async move {
        loop {
            let v = rx.borrow_and_update().clone();
            let Some(a) = app.upgrade() else { return };
            send(&a, v);
            drop(a);
            if rx.changed().await.is_err() {
                return;
            }
        }
    });
}

/// The most bytes of one piece of [`App::approval_text`].
const PIECE_BYTES: usize = 64 * 1024;

/// The piece of `whole` from byte `offset`, which ends on a character boundary; an offset that
/// is not one is [`AppError::Invalid`].
fn piece(whole: &str, offset: i64) -> Result<UiEntryText, AppError> {
    let bad = || AppError::Invalid("no text at that offset".into());
    let from = usize::try_from(offset).map_err(|_| bad())?;
    let rest = whole.get(from..).ok_or_else(bad)?;
    let mut end = rest.len().min(PIECE_BYTES);
    while !rest.is_char_boundary(end) {
        end -= 1;
    }
    let next = from + end;
    Ok(UiEntryText {
        text: rest[..end].to_owned(),
        next: (next < whole.len()).then_some(next as i64),
    })
}

#[cfg(test)]
mod piece_tests {
    use super::*;

    #[test]
    fn pieces_join_to_the_whole_on_character_boundaries() {
        let whole = format!("a{}", "é".repeat(PIECE_BYTES));
        let (mut at, mut joined, mut pieces) = (Some(0), String::new(), 0);
        while let Some(offset) = at {
            let p = piece(&whole, offset).unwrap();
            assert!(p.text.len() <= PIECE_BYTES);
            joined.push_str(&p.text);
            at = p.next;
            pieces += 1;
        }
        assert_eq!(joined, whole);
        assert_eq!(pieces, 3);
        // Inside the second byte of an "é", or past the end.
        assert!(piece(&whole, 2).is_err());
        assert!(piece(&whole, whole.len() as i64 + 1).is_err());
        assert!(piece(&whole, -1).is_err());
    }
}
