//! The UI's value types.

use crate::broker::GrantScope;
use crate::surfaces::{StoredSurface, SurfaceInput};
use crate::ui_slots::{SlotEntry, SlotName};
use flutter_rust_bridge::frb;

/// A surface pinned to Home, in Home order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSurface {
    pub id: String,
    pub catalog_id: String,
    /// A JSON array of A2UI v1.0 components.
    pub components_json: String,
    /// A JSON object: the surface's data model.
    pub data_json: String,
    /// The A2UI `surfaceId` it was pinned from; `pidroid:surface` updates address it by this.
    pub surface_key: String,
    /// The conversation it was pinned from, if known.
    pub conversation_id: Option<String>,
}

/// A surface the user pins ([`crate::app::App::pin_surface`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSurfaceInput {
    pub catalog_id: String,
    pub components_json: String,
    pub data_json: String,
    /// The A2UI `surfaceId` (`^[A-Za-z0-9_-]{1,64}$`).
    pub surface_key: String,
    /// The conversation the surface comes from: a pin always has one (its actions go there).
    pub conversation_id: String,
}

/// One entry an extension holds in a chat-screen slot ([`crate::ui_slots`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSlotSurface {
    /// The slot's name in the extension API (`status`, `statusLine`, `aboveComposer`,
    /// `belowComposer`).
    pub slot: String,
    /// The extension that set it.
    pub ext: String,
    pub key: String,
    pub catalog_id: String,
    /// A JSON array of A2UI v1.0 components.
    pub components_json: String,
    /// A JSON object: the entry's data model.
    pub data_json: String,
}

impl From<SlotEntry> for UiSlotSurface {
    fn from(e: SlotEntry) -> Self {
        Self {
            slot: e.slot.as_str().into(),
            ext: e.ext,
            key: e.key,
            catalog_id: e.catalog_id,
            components_json: e.components.to_string(),
            data_json: e.data.to_string(),
        }
    }
}

/// What one conversation shows in each slot, in display order ([`crate::app::App::watch_ui_slots`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiSlots {
    pub conversation_id: String,
    pub status: Vec<UiSlotSurface>,
    /// The one entry set last, if any.
    pub status_line: Option<UiSlotSurface>,
    pub above_composer: Vec<UiSlotSurface>,
    pub below_composer: Vec<UiSlotSurface>,
    /// The dialog an extension run shows in place of the composer, if any: the oldest waiting
    /// one; the others wait behind it.
    pub custom_input: Option<UiCustomInput>,
    /// The task ids of the conversation's extension runs that have not ended, oldest first: a
    /// run row ([`UiRunRow`]) whose task is among them is still running.
    pub live_runs: Vec<String>,
    /// The task ids of the conversation's tool calls with a dialog waiting, the one shown
    /// ([`UiSlots::custom_input`]) and those queued behind it, oldest first.
    pub asking_tasks: Vec<String>,
}

/// A dialog of an extension run ([`crate::ui_runs`]): an A2UI surface shown in place of its
/// conversation's composer until the user answers it
/// ([`crate::ui::api::answer_ask`]) or cancels it. Taps inside it use the surface
/// key `custom:<run_id>:<n>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiCustomInput {
    /// The run's Durable task id.
    pub run_id: String,
    /// The extension the run or tool call belongs to, as Rust attributes it.
    pub ext: String,
    /// Who the header says asks: `<ext> extension` for a command's or tap's dialog; for a
    /// tool's dialog `Assistant` (a built-in's) or `Assistant (<ext> extension)` (an installed
    /// extension's).
    pub asker: String,
    /// Whether a tool call asks and not an extension run: Back leaves a tool's dialog waiting.
    pub from_tool: bool,
    /// The dialog's number in the run (1 for its first).
    pub n: u32,
    pub catalog_id: String,
    /// A JSON array of A2UI v1.0 components.
    pub components_json: String,
    /// A JSON object: the surface's data model.
    pub data_json: String,
    /// Shown above the surface, cleaned and cut to 80 characters.
    pub title: Option<String>,
}

impl UiSlots {
    /// Sorts `entries` (as [`crate::surfaces::SurfaceStore::slots_for`] orders them) into slots.
    pub(crate) fn from_entries(
        conversation_id: &str,
        entries: Vec<SlotEntry>,
        custom_input: Option<UiCustomInput>,
        live_runs: Vec<String>,
        asking_tasks: Vec<String>,
    ) -> Self {
        let mut out = Self {
            conversation_id: conversation_id.into(),
            custom_input,
            live_runs,
            asking_tasks,
            ..Self::default()
        };
        for e in entries {
            match e.slot {
                SlotName::Status => out.status.push(e.into()),
                SlotName::StatusLine => out.status_line = Some(e.into()),
                SlotName::AboveComposer => out.above_composer.push(e.into()),
                SlotName::BelowComposer => out.below_composer.push(e.into()),
            }
        }
        out
    }
}

impl From<StoredSurface> for UiSurface {
    fn from(s: StoredSurface) -> Self {
        Self {
            id: s.id,
            catalog_id: s.catalog_id,
            components_json: s.components_json,
            data_json: s.data_json,
            surface_key: s.surface_key,
            conversation_id: s.conversation_id,
        }
    }
}

impl From<UiSurfaceInput> for SurfaceInput {
    fn from(s: UiSurfaceInput) -> Self {
        Self {
            catalog_id: s.catalog_id,
            components_json: s.components_json,
            data_json: s.data_json,
            surface_key: s.surface_key,
            conversation_id: Some(s.conversation_id),
        }
    }
}

/// A transient message from an extension run (a tap on its surface, or its command): its
/// `ctx.ui.notify` text, or why it failed or did not run. The app shows it briefly (a snackbar)
/// naming the extension; it is not stored ([`crate::app::App::watch_run_notices`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiRunNotice {
    /// The conversation the run ran in.
    pub conversation_id: String,
    /// The extension Rust routed the run to; empty when a run that did not start names none Rust knows.
    pub ext: String,
    /// `info`, `warning` or `error` (a failure is `error`).
    pub level: String,
    /// The run's text, cleaned of control and format characters and cut to 300 characters; a
    /// failure's starts with `Failed: `.
    pub message: String,
}

/// A command an extension registered, as the composer's `/` sheet lists it
/// ([`crate::app::App::commands`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiCommand {
    /// What [`crate::app::App::run_command`] takes: `<ext>/<name>`.
    pub id: String,
    /// `/<name>` when one extension registers the name; when two or more do, `/<name>:<n>` on
    /// each, `n` counting from 1 in extension load order.
    pub label: String,
    /// The extension's text, cleaned of control and format characters and cut to 200
    /// characters.
    pub description: String,
    /// The extension that registered it.
    pub ext: String,
}

/// A message a surface's renderer sends the agent ([`crate::app::App::submit_ui_message`]):
/// a2ui_core's `ActionMessage` or `ErrorMessage` with the host's context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiRendererMessage {
    /// The surface it comes from: the A2UI `surfaceId` (`^[A-Za-z0-9_-]{1,64}$`) of an inline
    /// or pinned surface, a tool item's key (`tool:<entry id>:<call id>`, at most 278
    /// bytes) for a tool view (P6), or `slot:<slot>:<ext>:<key>` for an extension's slot
    /// surface (its taps run the extension's `onAction`, not a turn).
    pub surface_key: String,
    /// The surface's conversation: an inline surface's, a pinned row's; `None`: the one shown.
    pub conversation_id: Option<String>,
    /// The message's `toJson()`, opaque to Rust beyond its size and shape.
    pub message_json: String,
    /// For an error: the render that drew the surface, the entry id of its `render_ui` result
    /// ([`UiToolCall::result_id`]; call ids can repeat or be empty); the runtime reports each
    /// render once, and only the newest render of the surface.
    pub render_id: Option<String>,
}

/// What a conversation item shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiItemKind {
    User,
    Assistant,
    Tool,
    /// An assistant entry's reasoning (its thinking blocks), before the entry's other items;
    /// the UI shows it collapsed.
    Thinking,
    /// An extension run's row ([`UiItem::run`]).
    Run,
    /// A line of the app's own about something that happened here ([`UiItem::text`]).
    Note,
    /// A question a tool asked and what the user did with it ([`UiItem::exchange`]).
    Exchange,
}

/// A question a tool asked, in the assistant's place, and the user's answer. Runtime-reported,
/// like the rest of [`UiItem`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiExchange {
    /// Who asked, when that is more than the assistant ("Assistant (quiz extension)").
    pub asker: Option<String>,
    /// Markdown.
    pub question: String,
    /// `None`: the user dismissed the question.
    pub answer: Option<UiExchangeAnswer>,
}

/// What the user put in, and the label of the tapped button where that alone does not say what
/// they chose. Plain text, never Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiExchangeAnswer {
    pub fields: Vec<UiExchangeField>,
    pub button: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiExchangeField {
    pub label: Option<String>,
    pub value: String,
}

/// What a [`UiItemKind::Run`] item ran: an extension's command, or its handler of taps on its
/// surfaces. Runtime-reported, like the rest of [`UiItem`]; the app attaches the approval cards
/// of task `task_id` to the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiRunRow {
    /// The run's Durable task id.
    pub task_id: String,
    pub ext: String,
    /// The command's name; `None` for a tap's run.
    pub command: Option<String>,
    /// The text typed after the command (empty for a tap's run).
    pub args: String,
    /// The tapped component's action name; `None` for a command.
    pub action: Option<String>,
    /// How the run ended, once it ended without succeeding.
    pub outcome: Option<UiRunOutcome>,
}

/// How an extension run that did not succeed ended. Runtime-reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UiRunOutcome {
    Failed,
    Stopped,
}

/// One tool call of a [`UiItemKind::Tool`] item, completed by its result once done. Every
/// field is runtime-reported, like all of [`UiItem`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiToolCall {
    pub call_id: String,
    pub name: String,
    /// The call's arguments as JSON; `None` when not held (a result whose call is not loaded) or
    /// over `MAX_UI_JSON`.
    pub args_json: Option<String>,
    /// The call has a result.
    pub done: bool,
    /// The result's entry id (decimal), when it has one: for `render_ui`, the render a surface
    /// error names ([`UiRendererMessage::render_id`]).
    pub result_id: Option<String>,
    pub is_error: bool,
    /// The result's `details` as JSON; `None` when absent or over `MAX_UI_JSON`.
    pub details_json: Option<String>,
    /// The built-in the result is stamped with (`details._pidroid`), for its [`UiToolView`];
    /// `None` before the result, or unstamped. Runtime-reported like the rest.
    pub ext: Option<String>,
    pub ver: Option<String>,
}

/// A built-in tool's view (spec §7.6), from the `pidroid.toolViews` of the built-ins'
/// `package.json`s, read from the running build (`crate::jsbuild::Derived`). Trusted
/// metadata (PiDroid's own build), but `summary` and `components_json` render agent data:
/// `summary` placeholders (`{args.<key>}`, `{details.<key>}`) take the call's top-level
/// values, and the components bind `{args, details, output, status}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiToolView {
    pub ext: String,
    pub ver: String,
    pub tool: String,
    pub display_name: String,
    /// One of `file`, `search`, `web`, `share`, `open`, `bell`, `ui`, `tool`, `key`.
    pub icon: String,
    pub summary: String,
    /// A JSON array of A2UI v1.0 components with one `root`, if the view has any.
    pub components_json: Option<String>,
    /// A built-in's view (embedded at build time); `false` for an installed extension
    /// version's. Only a built-in's view may stand in for a row whose own
    /// version declares none.
    pub builtin: bool,
}

/// One row of the conversation, oldest first.
///
/// Every field is runtime-reported (the runtime's `ui_conversation` pushes, capped in Rust):
/// the runtime can forge any row, a user row included, so the UI draws all of it inside an
/// agent-content box and never as PiDroid's own text. Only `truncated_bytes` adds Rust's own
/// cuts to the runtime's count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiItem {
    /// The entry id; `"tool:<assistant entry id>:<callId>"` for a tool item (call ids repeat
    /// across turns), which is also its tool view's surface key; `"thinking:<assistant entry
    /// id>"` for a thinking item.
    pub key: String,
    pub kind: UiItemKind,
    /// User text, assistant Markdown, tool output, or thinking Markdown (empty when all of it
    /// was redacted).
    pub text: String,
    /// An assistant entry's error (`"stopped"` when aborted).
    pub error: Option<String>,
    /// Set for [`UiItemKind::Tool`].
    pub tool: Option<UiToolCall>,
    /// Set for [`UiItemKind::Run`].
    pub run: Option<UiRunRow>,
    /// Set for [`UiItemKind::Exchange`].
    pub exchange: Option<UiExchange>,
    /// A user item made by a surface: `action` (its text is the surface's
    /// `userMessage` or `Action: <name>`, agent-written) or `error`; `scheduled` or `extension`
    /// for a schedule's or an extension's message; `None` for typed input.
    /// The UI marks such items in its own chrome. Runtime-reported, like the rest.
    pub origin: Option<String>,
    /// The extension that sent a user item with `origin` `extension` (at most 64 characters,
    /// card-unsafe characters replaced); the UI labels the item `via <name>`.
    pub ext: Option<String>,
    /// A user item whose turn invoked a skill from the composer: its name (at
    /// most 64 characters, card-unsafe characters replaced); the item's `text` is then only what
    /// was typed, never the skill's body. The UI shows a `Skill: <name>` chip. Runtime-reported,
    /// like the rest.
    pub skill: Option<String>,
    /// A user item whose turn was made from a prompt template picked in the composer: its
    /// name (at most 64 characters, card-unsafe characters replaced). The item's
    /// `text` is the template's expansion, the user's own message. The UI shows a
    /// `Prompt: <name>` label. Runtime-reported, like the rest.
    pub template: Option<String>,
    /// A [`UiItemKind::Thinking`] item whose entry has reasoning the provider redacted; `false`
    /// for other kinds. Runtime-reported, like the rest.
    pub redacted: bool,
    /// When a user item was sent, an assistant item's response ended or a question was answered, in Unix
    /// milliseconds; `None` for other kinds, and for an entry without a usable time.
    /// Runtime-reported, like the rest.
    pub at_ms: Option<i64>,
    /// Bytes the caps cut or dropped from this item (`MAX_UI_TEXT`, `MAX_UI_JSON`). An
    /// assistant entry's cuts, its thinking's included, count on its assistant item, or on its
    /// first tool item when it has none.
    pub truncated_bytes: i64,
}

/// The conversation as the UI shows it: the newest of the held block's entries (at most
/// `MAX_SNAPSHOT_ITEMS` items and `MAX_SNAPSHOT_BYTES`, more after "Show older messages")
/// assembled into items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiConversation {
    /// Grows on every change.
    pub rev: i64,
    pub items: Vec<UiItem>,
    /// Older entries exist that are not shown (held or not).
    pub has_earlier: bool,
    /// [`crate::app::App::load_earlier`] can add items: held entries are left out, or
    /// `has_earlier` and an entry is held to page back from. The UI shows "Show older messages"
    /// only while this is set.
    pub can_load_earlier: bool,
    /// The items are of an earlier part of the conversation, and newer entries exist
    /// ([`crate::app::App::load_later`], [`crate::app::App::show_latest`]).
    pub has_later: bool,
    /// The conversation these items belong to (a decimal Durable conversation id); empty
    /// before the first push.
    pub conversation_id: String,
}

/// One row of the conversation list ([`crate::app::App::watch_conversations`]): pinned rows
/// first, then the most recently updated. Every field is runtime-reported: `title` is
/// untrusted text (card-unsafe characters and line breaks stripped, at most 200 bytes) that the
/// UI shows as plain single-line text, never Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiConversationMeta {
    /// A decimal Durable conversation id.
    pub id: String,
    pub title: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub pinned: bool,
    /// The user archived it: the lists show it only on asking. Runtime-reported like `pinned`;
    /// it decides display only.
    pub archived: bool,
    /// An extension run's dialog (custom input) for this conversation is showing or queued,
    /// so it waits for the user. Read from the policy database, not reported by the runtime.
    pub waiting: bool,
}

/// A piece of the whole text of an item whose text the feed cut ([`crate::app::App::entry_text`]):
/// untrusted, like every item's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiEntryText {
    pub text: String,
    /// The offset of the next piece; `None` at the end.
    pub next: Option<i64>,
}

/// What [`crate::app::App::search_conversations`] found, the conversation updated last first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiConversationSearch {
    pub hits: Vec<UiConversationHit>,
    /// Some matches or some of the history are left out.
    pub partial: bool,
}

/// A conversation a search found by a message. Every field is runtime-reported: `excerpt` is untrusted text
/// (card-unsafe characters stripped, at most 1000 bytes) that the UI shows as plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiConversationHit {
    pub id: String,
    /// `user` or `assistant`, whoever said `excerpt`.
    pub who: String,
    pub excerpt: String,
    /// The decimal Durable entry id of the message: its item's key, for [`crate::app::App::show_entry`].
    pub entry_id: String,
}

/// One tool call of the current round, live. Every field is runtime-reported, like all of
/// [`UiLive`]: a `task_id` only positions a trusted card, never fills it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSlot {
    pub call_id: String,
    /// The call's tool task: a pending approval's `task_id` when the call waits on one.
    pub task_id: Option<String>,
    /// The tool tasks of the call's unfinished nested calls (a codemode script's, and theirs),
    /// in task order: their pending approvals show under this call's row too.
    pub nested_task_ids: Vec<String>,
    pub name: String,
    /// `pending`, `running`, `sleeping`, `waiting` or `done`.
    pub status: String,
    /// Running output.
    pub output: Option<String>,
    pub details_json: Option<String>,
    /// The built-in the slot's details are stamped with (`details._pidroid`), if any.
    pub ext: Option<String>,
    pub ver: Option<String>,
    /// Bytes the caps cut or dropped from this slot.
    pub truncated_bytes: i64,
}

/// The conversation's live state. Every field is runtime-reported (the UI draws it as agent
/// content). `streaming`, `streaming_thinking` and `failure` are cut to `MAX_UI_TEXT` like
/// every text field, but the bytes cut from them are not counted anywhere (only slots carry
/// `truncated_bytes`). Once the agent stops, only `agent` stays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiLive {
    /// A run is under way.
    pub busy: bool,
    /// The text of the answer being streamed.
    pub streaming: Option<String>,
    /// The reasoning of the answer being streamed, while it has any.
    pub streaming_thinking: Option<String>,
    /// When the next model request is retried (epoch ms).
    pub retry_at_ms: Option<i64>,
    /// Why the newest run ended without an answer (`"<reason>: <detail>"`).
    pub failure: Option<String>,
    pub slots: Vec<UiSlot>,
    /// The shown conversation's model and context use; `None` before it is known. It outlives
    /// the agent that reported it, until another conversation is shown.
    pub agent: Option<UiChatAgent>,
    /// The composer's sends not yet in the transcript, in send order.
    pub waiting: Vec<UiWaiting>,
    /// The runtime has reported since this agent opened or this conversation was selected. It
    /// matters only when `agent` is `None`: `false` means the model is still loading, `true`
    /// that the conversation has none.
    pub loaded: bool,
}

/// A message the composer sent that is not in the transcript yet. Runtime-reported, so the UI draws it as agent
/// content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiWaiting {
    pub id: String,
    pub state: UiWaitingState,
    /// The typed text, cut for display; the full text goes back to the composer on withdrawal.
    pub text: String,
    /// File names.
    pub attachments: Vec<String>,
    pub skill: Option<String>,
    pub template: Option<String>,
}

/// Where a waiting message stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiWaitingState {
    /// Queued behind the run under way.
    Waiting,
    /// Queued with no run: the run failed. Retry sends it.
    NotSent,
    /// Withdrawn: the composer takes it back ([`returned_sends`](super::returned_sends)).
    Returned,
}

/// A withdrawn message in full, to put back into the composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiReturnedSend {
    pub id: String,
    pub text: String,
    pub attachments: Vec<UiDraftAttachment>,
    pub skill: Option<String>,
    pub template: Option<String>,
}

/// The shown conversation's model, thinking level and context use. Runtime-reported, so the UI
/// draws it as agent content. The id is valid ([`crate::models::valid_model_id`]) and the level
/// is one of [`crate::models::THINKING_LEVELS`]; the UI compares the id with `models()` to show
/// "model unavailable" (the name falls back to the id when pi-ai no longer lists the model, and
/// `context_window` is then `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiChatAgent {
    /// The conversation's provider id; empty when it is no shipped built-in or saved custom
    /// provider (one removed since).
    pub provider: String,
    /// The provider's display name (trusted Rust text: the table's, or the name the user
    /// saved); empty when `provider` is.
    pub provider_name: String,
    pub model_id: String,
    /// At most 128 characters on one line.
    pub model_name: String,
    pub thinking_level: String,
    /// Tokens the newest answer's request used; `None` after a compaction until the next answer.
    pub context_tokens: Option<i64>,
    pub context_window: Option<i64>,
    /// Whether the model takes images (images sent to any other model reach it as a note);
    /// `None` when the runtime does not know the model.
    pub images: Option<bool>,
    /// The conversation's folder (its working directory) when it is not `/workspace`;
    /// runtime-reported, shown only when it is a folder a conversation may have.
    pub folder: Option<String>,
}

/// One named field of an approval card, in card order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[frb]
pub struct UiField {
    pub name: String,
    pub value: String,
    /// `value` is a cut view of a longer text, which [`crate::app::App::approval_text`] reads
    /// (only on [`UiApproval::fields`]).
    #[frb(default = false)]
    pub cut: bool,
}

/// A pending approval as the trusted card shows it. Built only from `policy.db`'s pending
/// approvals (never from what the runtime reports); every text is Rust's.
#[derive(Debug, Clone, PartialEq, Eq)]
#[frb]
pub struct UiApproval {
    pub id: String,
    pub task_id: String,
    pub tool: String,
    /// The card's one line, Rust's text: "`<tool>` wants to open a page on `<host>`", …
    pub what: String,
    /// The tool's name in [`UiApproval::what`], at [`UiApproval::what_tool_at`], which the card
    /// shows as code: the caller chose it, so it must not read as Rust's words.
    pub what_tool: String,
    /// Where [`UiApproval::what_tool`] starts in [`UiApproval::what`], in UTF-16 code units.
    pub what_tool_at: i64,
    /// The host in [`UiApproval::what`] to show bold, at [`UiApproval::what_host_at`]; `None`
    /// when the line names none.
    pub what_host: Option<String>,
    /// Where [`UiApproval::what_host`] starts in [`UiApproval::what`], in UTF-16 code units (a
    /// Dart `String` index); 0 without one. Rust places it: the UI never searches the line.
    pub what_host_at: i64,
    /// The detail fields under the line: a `net` request's URL (`url`, shown unlabelled;
    /// `<url> (<pinned IP>)` on a hop pinned to a device on the local network), a device
    /// action's fields (labelled; a link's `origin` bold), an MCP call's `arguments` (their
    /// source text, compact). Empty for other kinds.
    pub fields: Vec<UiField>,
    /// The agent's explanation, shown apart under "The agent says".
    pub agent_says: Option<String>,
    /// `agent_says` is a cut view of a longer text, which
    /// [`crate::app::App::approval_text`] reads.
    #[frb(default = false)]
    pub agent_says_cut: bool,
    pub created_ms: i64,
    /// The conversation the request belongs to (a decimal Durable conversation id), which the
    /// card names outside it; `None` when there is none the user can open.
    pub conversation_id: Option<String>,
    /// Whether "Once" is a duration this card takes.
    pub once_allowed: bool,
    /// Whether "This conversation" and "1 hour" (the same conversation, for an hour) are offered
    /// (Rust's one test for it, which an answer applies too): the call is attributed to
    /// a conversation's thread, the card is not a local-network hop, and its request is neither
    /// once-only (share) nor a `request_grant`.
    pub conversation_allowed: bool,
    /// Whether "Always" is offered: not on a local-network hop, a once-only request or
    /// scheduled work.
    pub always_allowed: bool,
    /// Whether the card offers "Allow page" and "Allow site" (a page request: `net` with a URL,
    /// `GET`, not `local_network`).
    pub site_allowed: bool,
    /// A redirect hop to a device on the user's local network: the card offers only "Allow
    /// once" and "Deny" (Rust refuses any other answer), and `what` says so.
    pub local_network: bool,
    /// The registrable domain "Allow site and subdomains" covers, when the card offers it
    /// (Rust's one test for it, which an answer applies too); `None` hides the button.
    pub domain: Option<String>,
    /// A `net` card's saved keys that requests to its origin can use (spec C22): names only,
    /// card-safe, sorted, `provider-*` never listed; fixed when the card was filed. Empty for
    /// every other card.
    pub uses_keys: Vec<String>,
    /// Rust's line for [`UiApproval::uses_keys`], shown under the request fields; `None`
    /// without keys.
    pub keys_note: Option<String>,
    /// Rust's line the card adds under the scope help line while a lasting scope (This
    /// conversation, 1 hour, Always) is picked, when the grant reaches further than the card's
    /// line: a lasting `call /net/…` grant covers every method but `GET`/`HEAD` at its path
    /// (design "Card copy", B4), and a lasting folder grant covers any tool and operation.
    /// `None` on every other card.
    pub lasting_note: Option<String>,
    /// What an extension says about its own permission on this card; `None` on every
    /// other card. None of it is Rust's: the card shows it apart, under "The tool says".
    pub tool_says: Option<UiToolSays>,
    /// A picker card's heading (design "The generic picker"); `None` on every other card.
    pub choices_title: Option<String>,
    /// A picker card's items to choose from, in Rust's order, the ones `ticked` shown checked;
    /// answered with [`UiApprovalAnswer::picked`]. Empty on every other card.
    pub choices: Vec<UiChoice>,
    /// A picker card's items already allowed: shown ticked and disabled with their scope
    /// (B34: the card only adds; access is removed in Settings → Permissions). Empty on every
    /// other card.
    pub covered: Vec<UiCovered>,
    /// The most items one answer on a picker card may pick (the schema's `maxItems`, which
    /// an answer's [`UiApprovalAnswer::picked`] is held to): the card disables further ticks at it. 0 on every
    /// other card.
    pub max_pick: i64,
}

/// An extension's words on the card of its own permission: one line each, card-safe and
/// capped by Rust, but saying whatever the extension likes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiToolSays {
    pub title: String,
    /// What this request does.
    pub rows: Vec<UiField>,
    /// What a lasting Allow covers, in quotes; shown while a lasting scope is picked.
    pub covers: Option<String>,
    /// A second, wider scope a lasting answer may take ([`UiReach::Wider`]); `None` when the
    /// card offers this one only.
    pub wider: Option<UiWider>,
}

/// The wider scope of an extension's own permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiWider {
    /// Completes "Allow …" and "Deny …": "all past conversations".
    pub name: String,
    /// What it covers, in quotes; shown while a lasting scope is picked.
    pub covers: String,
}

/// One item on a picker card: Rust's own list of the source's items (one line, cut and
/// stripped of control characters before it reaches a card), never the agent's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiChoice {
    /// The item's id, which an answer names.
    pub id: String,
    pub title: String,
    /// Whether the card shows it checked at first (a plain Allow takes these).
    pub ticked: bool,
}

/// An item a grant already covers, on a picker card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiCovered {
    pub id: String,
    pub title: String,
    /// Rust's text for the covering grant: `Allowed · Always`, `Allowed · 1 hour`, `Allowed ·
    /// This conversation`.
    pub scope: String,
}

/// An undismissed Inbox notice, with its text written in Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNotice {
    pub id: i64,
    pub at_ms: i64,
    /// `CapabilityRequired`, `CapabilityOverflow`, `BudgetWarning`, `BudgetCap`,
    /// `StorageTerminal`, `RunFailed` (which can retry its conversation), `AwakePaused`,
    /// `ExtensionFailed`, `ExtensionFaulted` (which can turn its extension off),
    /// `TasksBlocked` (which can stop the tasks blocked on a turned-off extension),
    /// `McpUnreachable`, `McpChanged`, `AnytypeApprovalNeeded`, `McpSignInNeeded` (which can
    /// sign in to [`UiNotice::mcp_server`]), `DevicePermissionOff` (a device source's Android
    /// permission is off; no action).
    pub kind: String,
    pub title: String,
    pub body: String,
    /// What a `CapabilityRequired` notice can grant, `<verb> <path>` (`read /fs/shared/Photos`,
    /// that path and below); `None` when it grants nothing.
    pub request: Option<String>,
    /// The installed extension an `ExtensionFaulted` notice can turn off (Rust checked it was
    /// installed and active when the notice was added).
    pub extension: Option<String>,
    /// The conversation a `RunFailed` notice retries (a visible conversation id), so the UI
    /// can ask for a model for it when its Retry is refused with `model_unavailable`.
    pub conversation_id: Option<String>,
    /// For a `CapabilityRequired` notice that offers a grant of `net:<origin>`, the saved keys
    /// on that origin (spec C22), from the bindings in force when the Inbox was read: names
    /// only, card-safe, sorted, `provider-*` never listed. Empty otherwise.
    pub uses_keys: Vec<String>,
    /// Rust's line for [`UiNotice::uses_keys`]; `None` without keys.
    pub keys_note: Option<String>,
    /// The MCP server an `McpSignInNeeded` notice signs in to (Phase 5 P12); `None` for every
    /// other notice.
    pub mcp_server: Option<String>,
    /// For a `SourceUpdate` notice of an update that changed some of the carried-over changes, or could not carry
    /// them over: the version of PiDroid's own code that holds them.
    pub js_version: Option<i64>,
}

/// Something that waits for the user. Exactly one of the last three is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAsk {
    /// The ask's id, which [`crate::ui::api::answer_ask`] takes.
    pub id: String,
    /// The conversation it belongs to; `None` when there is none the user can open.
    pub conversation_id: Option<String>,
    /// When it was first asked, in milliseconds since the Unix epoch; `None` for a dialog stored
    /// by a release that kept no time.
    pub at_ms: Option<i64>,
    pub approval: Option<UiApproval>,
    /// The dialog its conversation shows now.
    pub dialog: Option<UiCustomInput>,
    pub review: Option<UiReview>,
}

/// The Inbox: what waits for an answer, notices (every kind but `CapabilityRequired` first, then
/// newest first) and skill proposals (oldest first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiInbox {
    /// Pending approvals (oldest first), then the dialog each conversation shows (at most one
    /// each, newest first), then the reviews waiting or being applied (oldest first).
    pub asks: Vec<UiAsk>,
    pub notices: Vec<UiNotice>,
    pub skills: Vec<UiSkillProposal>,
    /// The source change the user is asked to approve: at most one, a newer proposal
    /// replaces it.
    pub source: Option<UiSourceProposal>,
}

/// A proposed change to PiDroid's own JavaScript, built in Rust from the staged proposal and its passed build and
/// smoke tests. The description, the paths, the diff and the smoke details come from the agent or
/// from running its code: Rust replaced card-unsafe characters and capped each, and the UI shows them as untrusted
/// plain text. A change that failed its build or smoke tests never gets a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSourceProposal {
    /// For `answer_source_proposal`; new for every proposal.
    pub id: String,
    /// The agent's words, at most 300 characters.
    pub description: String,
    /// Every file that differs from the source in use now, in path order.
    pub files: Vec<UiSourceFile>,
    /// A unified diff of each, against the source in use now, cut by the extension card's rules.
    pub diff: Vec<UiDiffLine>,
    /// Diff lines the card leaves out, past the caps.
    pub truncated: i64,
    /// The candidate built (always true on a card).
    pub build_ok: bool,
    /// The smoke tests, in order.
    pub smoke: Vec<UiSmokeStep>,
    /// Always true: an installed change applies when the agent is idle.
    pub applies_when_idle: bool,
    /// The built-in model providers the change adds, changes or drops.
    pub providers: Vec<UiProviderCard>,
    /// The declared secrets' card entries, lines as [`UiProviderCard::lines`] (untrusted plain text).
    pub secrets: Vec<UiProviderCard>,
    /// The first 12 characters of the commit of the build this change is made on (the APK's).
    pub from_commit: String,
    /// The first 12 characters of the proposed commit.
    pub commit: String,
    /// The first lines of the commit messages since the shipped commit, oldest first: agent text, cleaned and cut.
    pub messages: Vec<String>,
    /// How many changed files outside `runtime-js/src` (anywhere in the repository) the commit has; they are not installed.
    pub outside_src: i64,
    /// When the proposal was made, in Unix milliseconds; `None` if none was recorded.
    pub created_ms: Option<i64>,
    /// The description of an earlier change of the user's that installing this one would lose; `None` when it loses none.
    pub left_out: Option<String>,
    /// That earlier change is not running: it waits to be checked against an updated PiDroid.
    pub left_out_waiting: bool,
}

/// One kept generation of PiDroid's own code (Settings, PiDroid's own code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiJsGeneration {
    /// What `set_js_generation` takes.
    pub id: i64,
    /// When it was installed (epoch ms).
    pub created_ms: i64,
    /// What the agent said the change was for, as the user saw it on the card.
    pub description: String,
    /// Why it was set aside, when it was: `retry_js_generation` tries it again, unless an update replaced it.
    pub parked: Option<String>,
    /// What became of it, in words for the user, when an update replaced it: there is nothing to try again.
    pub replaced: Option<String>,
    /// The code PiDroid runs now.
    pub active: bool,
    /// PiDroid was updated and could not check this version against it yet: the original code runs, and the next start
    /// checks again.
    pub waiting: bool,
}

/// What a kept version of PiDroid's own code changes (`js_version`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiJsVersion {
    /// The release the version is on, e.g. `2.5.0`, or a commit's first 12 hex digits.
    pub release: String,
    /// Newest first.
    pub changes: Vec<UiJsChange>,
    /// The whole version against that release.
    pub files: Vec<UiJsFile>,
}

/// One change of a version of PiDroid's own code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiJsChange {
    /// The commit the version holds, for a `js_version` diff; `None` for a change the new PiDroid already has.
    pub commit: Option<String>,
    /// The commit the user approved, for a `js_version` diff.
    pub approved: String,
    /// The first line of the message and the whole of it: the agent's words, card-safe.
    pub subject: String,
    pub message: String,
    pub time_ms: i64,
    /// What app updates did to it: `none`, `same` (the same lines added and removed), `changed`, `dropped` or `unreadable`.
    pub moved: String,
    /// The files of the held commit, or of the approved one when there is no held one.
    pub files: Vec<UiJsFile>,
    /// The files of the approved commit, when `moved` is `changed`.
    pub approved_files: Vec<UiJsFile>,
    /// When `moved` is `changed`, the paths of the files that differ from what the user approved.
    pub differing_files: Vec<String>,
}

/// One file a version of PiDroid's own code changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiJsFile {
    /// What a `js_version` diff takes.
    pub path: String,
    /// The path, card-safe.
    pub shown: String,
    /// `added`, `changed` or `deleted`; or what a change of kind made it: `executable`, `not_executable`, `symlink`,
    /// `file` or `submodule`.
    pub change: String,
    /// Lines added and removed; 0 for a binary file.
    pub added: i64,
    pub removed: i64,
    pub binary: bool,
    /// The file is part of the code PiDroid runs (`runtime-js/src`).
    pub run: bool,
}

/// One file of a proposed source change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSourceFile {
    pub path: String,
    /// Its size after the change; 0 when deleted.
    pub bytes: i64,
    /// The first 12 hex digits of the APK's version of the file (SHA-256); empty when the APK has none.
    pub base_hash12: String,
    /// `edited`, `new` or `deleted`.
    pub status: String,
}

/// One line of a source diff, without its newline.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UiDiffLine {
    /// `header`, `hunk`, `context`, `added`, `removed` or `closed` (a file left out because PiDroid closed while
    /// comparing it: [`crate::ui::api::retry_diff`]).
    pub kind: String,
    pub text: String,
    /// The second or a later row of a long line.
    pub continued: bool,
}

/// Which diff to page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDiffOf {
    /// `review`, `skill_proposal`, `skill_import`, `package_import` or `js_version`.
    pub kind: String,
    /// The review's, proposal's or staged skill or package review's id, or the version's number.
    pub id: String,
    /// For `js_version`: the change, one of its `commit` or `approved`; `None` for the whole version.
    pub commit: Option<String>,
    /// For `js_version`: the file (`UiJsFile::path`), which the diff is restricted to. For a skill or package kind:
    /// the text of this file as it is, in place of a diff (`SKILL.md`; for `package_import`, `skills/<name>` for that
    /// skill's `SKILL.md`, or `prompts/<name>`).
    pub path: Option<String>,
}

/// What there is to page of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDiffSummary {
    /// What `diff_files` and `diff_chunk` take.
    pub digest: String,
    pub chunks: i64,
    pub rows: i64,
    /// Files too large to compare on this phone.
    pub unreadable: i64,
}

/// One file of a paged diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDiffFile {
    /// The path, cleaned: untrusted plain text.
    pub shown: String,
    /// `added`, `changed` or `deleted`.
    pub change: String,
    pub added: i64,
    pub removed: i64,
    pub binary: bool,
    /// The chunk that holds the file's first row.
    pub first_chunk: i64,
}

/// One smoke test of a proposed source change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSmokeStep {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

/// The start of a text of untrusted content, cleaned, and what reads all of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiTextPreview {
    /// The first 4 KiB of the text.
    pub text: String,
    /// The text goes on past `text`.
    pub more: bool,
    /// Names the whole text (`diff_summary` of its [`UiDiffOf`]).
    pub digest: String,
}

/// `policy.db` keeps this and [`UiSkillFile`] (`skill_proposals.view_json`), so a field added to either needs
/// `#[serde(default)]` to read a released build's row.
///
/// A skill the agent proposed (`propose_skill`), built in Rust from the
/// snapshot of its draft. Every string but `id` comes from the skill's files (the agent wrote
/// them): Rust parsed the name and description itself and replaced card-unsafe characters, and
/// the UI shows them as untrusted plain text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UiSkillProposal {
    /// For `answer_skill_proposal` (used once).
    pub id: String,
    /// The skill's name, which is also its folder: `/files/skills/<name>`.
    pub name: String,
    pub description: String,
    /// The start of `SKILL.md`.
    // Not stored: each start makes it from the stored files.
    #[serde(skip)]
    pub skill_md: UiTextPreview,
    /// Every file, in path order.
    pub files: Vec<UiSkillFile>,
    /// The first rows of the diff from the skill now at `/files/skills/<name>` (or of the new files, whole).
    // Not stored: each start compares a stored proposal again, and a row must not depend on [`UiDiffLine`]'s shape.
    #[serde(skip)]
    pub preview: Vec<UiDiffLine>,
    /// The rows of the whole diff; more than `preview` holds when there is more to page.
    #[serde(default)]
    pub diff_rows: i64,
    /// Names the whole diff (`diff_summary`).
    #[serde(default)]
    pub diff_digest: String,
    /// Files whose change cannot be shown.
    #[serde(default)]
    pub diff_unreadable: i64,
    /// Files under `scripts/` that PiDroid cannot run (not `.js`).
    pub scripts: i64,
    /// Add replaces the skill now at `/files/skills/<name>` (the card says Update).
    pub replaces: bool,
    /// When the proposal was made, in Unix milliseconds; `None` if none was recorded.
    #[serde(default)]
    pub created_ms: Option<i64>,
}

/// A card asking the user to review a proposed change (reviewed-change design, section 4.2), drawn by the app. Rust
/// wrote every label and built every field from its own snapshot; strings that the proposer supplied have card-unsafe
/// characters replaced: show them as untrusted plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiReview {
    /// For `answer_ask`.
    pub id: String,
    /// Names the card as it is: an answer carries it, and is refused when the card was built again since.
    pub card_digest: String,
    /// What is reviewed: `extension`.
    pub kind: String,
    /// The conversation it was proposed in, when a tool call of one did: its card also shows there, under the call.
    pub conversation_id: Option<String>,
    /// That call's id, as the runtime reported it.
    pub call_id: Option<String>,
    /// Who asks: `PiDroid asks`.
    pub asks: String,
    /// The headline: `Install plan-notes 1.1.0?`.
    pub title: String,
    /// What the item says about itself, under `says_label`.
    pub says_label: String,
    pub says: Option<String>,
    /// What it will be able to do, above the content.
    pub sections: Vec<UiReviewSection>,
    /// The first rows of the diff against what is installed (or of the new files, whole).
    pub preview: Vec<UiDiffLine>,
    /// The rows of the whole diff; more than `preview` holds when there is more to page.
    pub diff_rows: i64,
    /// Names the whole diff (`diff_summary`).
    pub diff_digest: String,
    /// Files whose change cannot be shown.
    pub diff_unreadable: i64,
    /// What follows the content: what it brings along, the checks' result.
    pub notes: Vec<UiReviewSection>,
    /// The warning above the answers.
    pub warning: Option<String>,
    /// The yes button: `Install`.
    pub accept_label: String,
    /// Why the last attempt failed.
    pub reason: Option<String>,
    /// The yes button reads `Try again`.
    pub can_retry: bool,
    /// It cannot be applied: only Dismiss is offered.
    pub blocked: bool,
    /// The user said yes and it is being applied.
    pub applying: bool,
    /// How often the user has said yes: a card that failed the same way twice differs by it.
    pub attempt: i64,
    /// It took the place of an earlier proposal for the same thing.
    pub replaced: bool,
    /// When the proposal was made, in Unix milliseconds; `None` if none was recorded.
    pub created_ms: Option<i64>,
}

/// A titled group of lines on a review card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiReviewSection {
    /// Names the section for tests: `off`, `capabilities`, `providers`, `secrets`, `files`, `skills`, `checks`.
    pub key: String,
    pub title: Option<String>,
    pub lines: Vec<UiReviewLine>,
}

/// One line of a review card; an empty one is a gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiReviewLine {
    pub text: String,
    /// A heading within its section.
    pub strong: bool,
    /// Text the proposer wrote: shown in an agent frame with the framed lines around it.
    pub framed: bool,
    /// A digest or the like, in a fixed-width face.
    pub mono: bool,
}

/// One model provider on an install card: Rust wrote every line (names and hosts cleaned); show
/// them as untrusted plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiProviderCard {
    /// `added`, `removed` or `same`.
    pub change: String,
    /// The card's text for it, one line each: the heading (`Adds a model provider: <name>`), then
    /// `Changed from <previous>` for a changed declaration, the key line and the reach line.
    pub lines: Vec<String>,
}

/// An installed extension, for Settings → Extensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiExtension {
    pub name: String,
    /// Its active version; `None` when it is off.
    pub active: Option<String>,
    /// Every installed version, in install order.
    pub versions: Vec<UiExtensionVersion>,
    /// The tools of others that the loaded version's wrappers run code around.
    pub wraps: Vec<String>,
    /// It is off because it was written for an older PiDroid.
    pub needs_update: bool,
}

/// One installed version of an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiExtensionVersion {
    pub version: String,
    pub digest12: String,
    pub installed_ms: i64,
    /// Why its last load failed (Rust's text, cut and card-safe), if it did.
    pub load_error: Option<String>,
}

/// How long an answer or a grant lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiScope {
    Once,
    /// The conversation thread the card's call belongs to, until revoked (a card's
    /// `conversation_allowed`; refused on any other card and on a notice).
    ThisConversation,
    OneHour,
    Always,
}

/// What an answer on an approval card covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiReach {
    /// The request itself ("Allow", "Allow once", "Allow page").
    Page,
    /// Every request to the page's origin ("Allow site").
    Site,
    /// The origin's registrable domain and every subdomain of it ("Allow site and subdomains").
    SiteAndSubdomains,
    /// The wider scope of an extension's own permission ([`UiToolSays::wider`]), for a
    /// lasting Allow or Deny.
    Wider,
}

/// The user's answer to something that waits, for `answer_ask`. Exactly one is set, and it is of the ask's kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAnswer {
    pub approval: Option<UiApprovalAnswer>,
    pub dialog: Option<UiDialogAnswer>,
    pub review: Option<UiReviewAnswer>,
}

/// An answer on an approval card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiApprovalAnswer {
    pub allow: bool,
    pub scope: UiScope,
    pub reach: UiReach,
    /// The items the user picked on a picker card ([`UiPendingApproval::choices`]), with `allow`: each gets its own
    /// permission (`Once`: for this call only), and `reach` is not looked at. `None` takes the card as it is.
    pub picked: Option<Vec<String>>,
}

/// An answer to a dialog ([`UiCustomInput`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDialogAnswer {
    /// The tapped component's A2UI action, JSON; `None` dismisses the dialog.
    pub action_json: Option<String>,
}

/// An answer on a review card ([`UiReview`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiReviewAnswer {
    /// Apply exactly what the card showed; otherwise the proposal is dismissed.
    pub accept: bool,
    /// The [`UiReview::card_digest`] of the card the user answered.
    pub card_digest: String,
}

impl From<UiScope> for GrantScope {
    fn from(s: UiScope) -> Self {
        match s {
            UiScope::Once => GrantScope::Once,
            UiScope::ThisConversation => GrantScope::Conversation,
            UiScope::OneHour => GrantScope::OneHour,
            UiScope::Always => GrantScope::Always,
        }
    }
}

/// A device source with an Android runtime permission, one row of Settings → Device access
/// (P21): the release declarations' `androidPermission`, never the test file's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDeviceSource {
    /// The source root, e.g. `/device/calendar`: the row's link opens the grants at it or below.
    pub path: String,
    /// The source's name (UI text).
    pub title: String,
    /// Android's permission name, e.g. `android.permission.READ_CALENDAR`.
    pub permission: String,
    /// Shown before Android's dialog (UI text, the declaration's, word for word).
    pub disclosure: String,
}

/// A stored grant, for Settings → Permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiGrant {
    pub id: i64,
    /// `read`, `write` or `call`.
    pub verb: String,
    /// The resource path, shown in monospace under the sentence.
    pub path: String,
    /// `prefix`, `exact` or `files` (a folder's files, never their removal).
    pub matching: String,
    /// Rust's sentence for the grant, the row's first line ("Read files in `/files/notes` and
    /// below").
    pub sentence: String,
    /// Rust's status line: `Allow · Always`, `Allow · 1 hour · until 14:05`, …
    pub status: String,
    /// `allow`, `ask` or `deny`.
    pub mode: String,
    /// `once`, `conversation`, `1h` or `always`.
    pub scope: String,
    pub expires_ms: Option<i64>,
    /// A `conversation` grant's thread root id.
    pub conversation: Option<String>,
    /// An item grant's display name.
    pub label: Option<String>,
    /// For an allow on a `net` path, the saved keys on the origins it covers (spec C22), from
    /// the bindings in force when the list was read: names only, card-safe, sorted,
    /// `provider-*` never listed. Empty otherwise.
    pub uses_keys: Vec<String>,
    /// Rust's line for [`UiGrant::uses_keys`], the row's second subtitle line; `None` without
    /// keys.
    pub keys_note: Option<String>,
}

/// One audit row, for Settings → Activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAudit {
    pub id: i64,
    pub at_ms: i64,
    /// The audit kind, e.g. `ApprovalAnswered`.
    pub kind: String,
    /// The kind's fields as a JSON object.
    pub detail_json: String,
}

/// Today's model budget, for Settings → Budgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiBudget {
    /// The local date, `YYYY-MM-DD`.
    pub day: String,
    pub requests: i64,
    pub bytes: i64,
    pub limit_requests: Option<i64>,
    pub limit_bytes: Option<i64>,
    /// The Copy line for the limits (Providers, Budgets, the first-save snackbar; trusted Rust
    /// text): `PiDroid stops calling AI providers after 300 requests or 100 MB a day. …`.
    pub budget_line: String,
    /// The session's spend as the runtime reports it (`harness.usage()`), as JSON.
    pub usage_json: String,
}

/// A model the picker lists (pi-ai's, capped and cleaned in Rust): the name is runtime-reported
/// text, at most 128 characters on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiModel {
    /// A usable provider's id.
    pub provider: String,
    /// The provider's display name: Rust text for a built-in, the saved or extension-declared
    /// name otherwise (see `provider_badge`).
    pub provider_name: String,
    /// `Custom` for a custom provider, `Extension` for an extension's (Copy, Picker; Rust text),
    /// else `None`.
    pub provider_badge: Option<String>,
    pub id: String,
    pub name: String,
    /// Tokens.
    pub context_window: i64,
    /// The levels the model takes, in pi-ai's order (`off` … `max`).
    pub thinking_levels: Vec<String>,
    /// Whether the model takes images (images sent to any other model reach it as a note).
    pub images: bool,
}

/// A provider, model and thinking level: the default new conversations start from (Settings),
/// or a pick a conversation starts on ([`crate::ui::api::new_conversation`]). As the default,
/// every field is empty (`thinking_level` `off`, `available` false) when none is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAgentChoice {
    pub provider: String,
    pub model_id: String,
    pub thinking_level: String,
    /// Whether the model is in [`crate::ui::api::models`] (a usable provider that pi-ai lists
    /// it for); `false` when none is stored, after a key was removed or an update dropped the
    /// model: the user must pick another before a new conversation can start.
    pub available: bool,
}

/// A provider's state for Settings → Providers (spec C20). Nothing reports
/// `SignedIn` or `Expired` yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiProviderStatus {
    NoKey,
    KeyStored,
    NoKeyNeeded,
    KeyNeeded,
    NoModels,
    SignedIn,
    Expired,
    /// The extension that declares the provider is off: its row stays so the key can be removed.
    ExtensionOff,
}

impl From<crate::providers::registry::ProviderStatus> for UiProviderStatus {
    fn from(s: crate::providers::registry::ProviderStatus) -> Self {
        use crate::providers::registry::ProviderStatus as S;
        match s {
            S::NoKey => Self::NoKey,
            S::KeyStored => Self::KeyStored,
            S::NoKeyNeeded => Self::NoKeyNeeded,
            S::KeyNeeded => Self::KeyNeeded,
            S::NoModels => Self::NoModels,
            S::SignedIn => Self::SignedIn,
            S::Expired => Self::Expired,
            S::ExtensionOff => Self::ExtensionOff,
        }
    }
}

/// How a credential is obtained (C20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAuthKind {
    ApiKey,
    OAuth,
}

/// One way to authenticate to a provider (spec C20), such as `{api_key, ApiKey, "API key"}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAuthMethod {
    pub id: String,
    pub kind: UiAuthKind,
    /// Trusted Rust text.
    pub label: String,
}

/// A provider for Settings → Providers: a built-in row or a custom provider. Every text is
/// Rust's (the table's, or what the user saved and Rust checked). Never a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiProvider {
    /// The pi-ai id (`custom-<name>` for a custom provider).
    pub id: String,
    pub name: String,
    /// `"builtin"`, `"custom"` or `"extension"`.
    pub kind: String,
    pub status: UiProviderStatus,
    /// The status as Settings shows it (Copy, "Provider statuses").
    pub status_text: String,
    pub methods: Vec<UiAuthMethod>,
    /// The method of the stored credential; `None` without one.
    pub active_method: Option<String>,
    /// Who signed in. Nothing reports it yet, so it is always `None`.
    pub account_label: Option<String>,
    /// Where to get a key (built-ins with one, `scripts/builtin-overrides.json`, C23; an
    /// extension provider's declared hint).
    pub key_hint: Option<String>,
    /// The built-in page's key help, Rust text (Copy): `Get a key at <hint>.` or `Paste your
    /// <name> API key.` Built-ins only.
    pub key_help: Option<String>,
    /// The host (and a port other than the default) the key and the requests go to.
    pub origin_host: String,
    /// A usable credential is stored.
    pub has_key: bool,
    /// It takes a key (always for a built-in; the `Takes a key` switch for a custom one).
    pub takes_key: bool,
    /// A custom provider's model count; a built-in's or an extension provider's is its models in
    /// the running agent's list (0 while stopped).
    pub model_count: u32,
    /// Custom providers only.
    pub base_url: Option<String>,
    pub local_network: Option<bool>,
    pub models: Option<Vec<UiCustomModel>>,
    /// The extension that declares the provider (`kind` `"extension"` only: a built-in
    /// extension's or an installed one's name). With [`UiProvider::name`] and
    /// [`UiProvider::key_hint`] it is the extension's text, Rust-checked but untrusted:
    /// show it in an agent frame.
    pub extension_name: Option<String>,
    /// The running agent can fetch the provider's model list again (pi-ai's `refreshModels`: the
    /// provider has a dynamic list; false while stopped).
    pub can_refresh_models: bool,
}

/// A custom provider's model (`providers.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiCustomModel {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<u32>,
    pub images: bool,
}

/// A sealed secret's binding, for Settings → Secrets. Never its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSecret {
    pub name: String,
    pub origins: Vec<String>,
    /// Each of [`UiSecret::origins`]' `net` origin path (`/net/https/com.example.api/`), in the
    /// same order, shown in monospace under "Sent only to `<host>`" (P16). Empty text for an
    /// origin Rust cannot write as a path (never for a stored binding).
    pub origin_paths: Vec<String>,
    pub header: String,
    /// Set for a provider's key (`provider-<id>`): the provider's display name, from the
    /// registry (trusted Rust text).
    pub provider: Option<String>,
}

/// A secret an extension declares, for Settings → Secrets' field. Never its value. `label` and `hint` are the
/// extension's words (PiDroid's own when `builtin`); the rest is Rust's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDeclaredSecret {
    pub name: String,
    pub label: String,
    pub hint: Option<String>,
    /// The destinations, as [`crate::app::App::set_declared_secret`] takes them.
    pub origins: Vec<String>,
    /// The destinations as a sentence names them.
    pub hosts: String,
    /// The extensions that declare it.
    pub used_by: Vec<String>,
    pub builtin: bool,
    pub saved: bool,
    /// What to say when the saved value is not sent as the declaration says.
    pub saved_note: Option<String>,
}

/// A custom provider as Settings → Providers saves it ([`crate::app::App::save_custom_provider`]).
/// The key is a separate argument of the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiCustomProviderInput {
    /// The provider edited (its name cannot change); `None` adds one.
    pub original: Option<String>,
    pub name: String,
    pub base_url: String,
    pub takes_key: bool,
    pub local_network: bool,
    pub models: Vec<UiCustomModel>,
}

/// A custom provider's model list from its server (Fetch models): untrusted ids, already
/// checked and cleaned in Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiFetchedModels {
    pub ids: Vec<String>,
    /// Entries dropped for an id Rust does not support.
    pub unsupported: u32,
    /// More than 200 ids were left; the first 200 are shown.
    pub truncated: bool,
}

/// What a surface's media component shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiMediaKind {
    Image,
    Video,
    Audio,
}

impl From<UiMediaKind> for crate::media::MediaKind {
    fn from(k: UiMediaKind) -> Self {
        match k {
            UiMediaKind::Image => Self::Image,
            UiMediaKind::Video => Self::Video,
            UiMediaKind::Audio => Self::Audio,
        }
    }
}

/// A staged media file in the app cache: Flutter shows the file at `path` (an image already
/// re-encoded by the converter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiMedia {
    pub path: String,
    pub mime: String,
}

/// What [`crate::app::App::open_link`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiOpenLink {
    /// `opened`, `ask` (the user is asked: `approval_id` names the pending approval) or
    /// `denied`.
    pub status: String,
    pub approval_id: Option<String>,
}

/// A prompt template for the composer's Prompts section: a
/// `/files/prompts/<name>.md` file as the `prompt-templates` built-in lists it, capped and
/// cleaned by Rust ([`crate::templates::cap_templates`]). Every field is untrusted plain text
/// from the file, shown inside `AgentContentFrame`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiTemplate {
    /// The file name without `.md`: 1-64 characters of `[A-Za-z0-9._-]`.
    pub name: String,
    /// The frontmatter's `description`, else the body's first non-blank line (60 characters
    /// and `...`); at most 1024 characters.
    pub description: String,
    /// The frontmatter's `argument-hint`, at most 200 characters.
    pub argument_hint: Option<String>,
}

/// A conversation's Markdown export, staged for Save or Share
/// ([`crate::app::App::export_markdown`]): [`path`](Self::path) is the file directly inside the
/// cache's `export/` directory (Kotlin's `ExportFiles.staged` accepts nothing else),
/// [`name`](Self::name) its file name (`<title> <yyyy-mm-dd>.md`, cleaned: the save picker's
/// suggestion), [`bytes`](Self::bytes) its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiExportFile {
    pub path: String,
    pub name: String,
    pub bytes: i64,
}

/// A conversation's bug report, staged for Share ([`crate::app::App::export_bug_report`]):
/// like [`UiExportFile`], plus the share sheet's `subject`. [`name`](Self::name) and
/// [`subject`](Self::subject) are built from the title with saved secrets redacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiBugReportFile {
    pub path: String,
    pub name: String,
    pub bytes: i64,
    pub subject: String,
}

/// What the build and the phone are, for Settings → Diagnostics and the bug report's
/// `manifest.json` (`build`): one source ([`crate::ui::debug_info::collect`]), so the two cannot
/// drift apart. Nothing secret, nothing of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDebugInfo {
    /// The app's `versionName` (the host's).
    pub app_version_name: String,
    /// The app's `versionCode` (the host's).
    pub app_version_code: i64,
    /// The core's crate version.
    pub core_version: String,
    /// The build's commit (`<40 hex>`, `-dirty` appended when tracked files differed, or
    /// `unknown`), set by `build.rs`.
    pub git_commit: String,
    /// The SHA-256 of the bundled runtime resources (the JS runtime's build), lowercase hex.
    pub runtime_build: String,
    /// The bundled packages' versions and import-map hash (`ext::api_stamp`).
    pub api_stamp: String,
    /// Pi Durable's stored schema version (`harness.db`); `None` before the first start.
    pub harness_schema: Option<i64>,
    /// `policy.db`'s schema version this build reads and writes.
    pub policy_schema: i64,
    /// `surfaces.db`'s schema version this build reads and writes.
    pub surfaces_schema: i64,
    /// The operating system, as the UI reports it.
    pub platform: String,
    /// The core's target (`<os>-<arch>`).
    pub target: String,
    /// Android's `ro.build.version.release` (e.g. `16`); `None` off Android.
    pub android_release: Option<String>,
    /// Android's `ro.build.version.sdk` (the API level).
    pub android_sdk: Option<String>,
    /// `ro.product.manufacturer`.
    pub device_manufacturer: Option<String>,
    /// `ro.product.model`.
    pub device_model: Option<String>,
    /// `ro.build.fingerprint`: the system image's build id, shared by every phone of its build.
    pub build_fingerprint: Option<String>,
    /// What the process record holds (`trusted_supervisor::record`); `None` without one.
    pub trusted_process: Option<UiTrustedProcess>,
}

/// The trusted process's record, for Settings → Diagnostics. Times are ms since the epoch,
/// durations ms or µs, sizes kB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiTrustedProcess {
    pub since_ms: i64,
    pub running: bool,
    pub app_starts: u32,
    pub restarts: u32,
    pub last_restart_ms: Option<i64>,
    pub spawn_failures: u32,
    pub unanswered: u32,
    /// PiDroid's other processes that Android stopped.
    pub other_stops: u32,
    /// PiDroid's other processes that crashed or stopped responding.
    pub other_crashes: u32,
    pub start_ms: Option<i64>,
    pub start_highest_ms: Option<i64>,
    pub ready_after_return_ms: Option<i64>,
    pub ready_after_return_highest_ms: Option<i64>,
    pub ping_us: Option<i64>,
    pub ping_highest_us: Option<i64>,
    pub big_ping_us: Option<i64>,
    pub big_ping_highest_us: Option<i64>,
    pub pss_kb: Option<i64>,
    pub pss_highest_kb: Option<i64>,
    pub private_kb: Option<i64>,
    pub private_highest_kb: Option<i64>,
    pub swap_pss_kb: Option<i64>,
    pub swap_pss_highest_kb: Option<i64>,
}

/// A skill, for Settings → Skills: the `skills` built-in's index as it last pushed it
/// (`ui_skills`), cleaned and capped by Rust, merged with Rust's review record. `name`,
/// `description` and `diagnostics` are untrusted plain text (card-unsafe characters replaced);
/// `state_text` and `source_text` are Rust's own copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSkill {
    /// The review record's key: `user/<dir>` for a skill of yours (what [`review_skill`],
    /// [`set_skill_on`] and [`delete_skill`] take), `ext/<extension>/<path>` for an
    /// extension's (review and on/off; never deleted: it goes with its extension),
    /// `builtin/<dir>` for a built-in one (which none takes).
    ///
    /// [`review_skill`]: crate::ui::api::review_skill
    /// [`set_skill_on`]: crate::ui::api::set_skill_on
    /// [`delete_skill`]: crate::ui::api::delete_skill
    pub key: String,
    pub name: String,
    pub description: String,
    /// `builtin`, `user` or `extension`.
    pub source: String,
    /// `Built in`, `Your skill` or `From extension <extension> <version>`.
    pub source_text: String,
    /// `on`, `off`, `needs_review`, `changed`, `too_large` or `name_taken`.
    pub state: String,
    /// The state as Settings shows it: `On`, `Off`, `Needs review`, `Changed since review`,
    /// `Too large`, `Name taken by a built-in skill`, `Name taken by your skill <name>` or
    /// `Name taken by extension <extension>`.
    pub state_text: String,
    pub diagnostics: Vec<String>,
    /// Files under `scripts/` that PiDroid cannot run (not `.js`).
    pub scripts: i64,
    /// Where a skill of yours came from, when from a git URL.
    pub origin: Option<UiSkillOrigin>,
}

/// The git source of a skill (plain text). `url`, `reference` and `folder` are what you typed;
/// `commit` and `kind` are what the fetch reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSkillOrigin {
    pub url: String,
    /// Empty for the repository's default branch.
    pub reference: String,
    /// Empty for the repository's top.
    pub folder: String,
    pub commit: String,
    /// `branch`, `tag` or `commit`.
    pub kind: String,
}

/// What fetching a skill from a git URL found: a review, or the folders that hold a skill
/// when the one asked for does not, or nothing new.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[frb]
pub struct UiSkillFetch {
    pub review: Option<UiSkillReview>,
    pub folders: Vec<String>,
    /// How many more folders hold a skill but are not listed: PiDroid can't use their names.
    #[frb(default = 0)]
    pub skipped_folders: i64,
    pub up_to_date: bool,
}

/// A skill staged for review in Settings → Skills: a skill of yours as its
/// files are now ([`crate::ui::api::review_skill`]) or an imported archive, held in memory
/// ([`crate::ui::api::import_skill`]). `name` and `description` are Rust's own parse of the
/// `SKILL.md` frontmatter ([`crate::skills::frontmatter`]); they, `skill_md` and the paths are
/// untrusted plain text (card-unsafe characters replaced). Turn on
/// ([`crate::ui::api::approve_skill`]) records exactly these files' `hash`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSkillReview {
    /// What [`crate::ui::api::approve_skill`] takes (used once).
    pub id: String,
    /// `user/<name>`: where Turn on puts it.
    pub key: String,
    pub name: String,
    pub description: String,
    /// The start of `SKILL.md`.
    pub skill_md: UiTextPreview,
    /// Every file, in path order.
    pub files: Vec<UiSkillFile>,
    /// Files under `scripts/` that PiDroid cannot run (not `.js`).
    pub scripts: i64,
    /// Turn on replaces the files now at `/files/skills/<name>` (always, for a skill of yours).
    pub replaces: bool,
    /// The SHA-256 of the files (lowercase hex) that Turn on records.
    pub hash: String,
    /// Where the files were fetched from, when from a git URL.
    pub origin: Option<UiSkillOrigin>,
    /// For a fetched skill that replaces one of yours, the first rows of the diff from the installed files.
    pub preview: Vec<UiDiffLine>,
    /// The rows of the whole diff.
    pub diff_rows: i64,
    /// Names the whole diff (`diff_summary`); empty when nothing is compared.
    pub diff_digest: String,
    /// Files whose change cannot be shown.
    pub diff_unreadable: i64,
}

/// What an imported file is ([`crate::ui::api::import_skill`]): exactly one of a
/// single skill's review or a Pi package's review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiImport {
    pub skill: Option<UiSkillReview>,
    pub package: Option<UiPackageReview>,
}

/// A Pi package staged for review (spec "Pi package import"), held in memory: the
/// skills and prompts Import writes, every one new and shown in full, and
/// the items left out with Rust's reason. Every string but `id` is untrusted plain text from
/// the package, cleaned as a skill's review cleans it (card-unsafe characters replaced; names,
/// items and reasons cut to 300 characters). Import ([`crate::ui::api::approve_package`])
/// writes exactly these items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPackageReview {
    /// What [`crate::ui::api::approve_package`] takes (used once).
    pub id: String,
    /// `package.json`'s `name` (any npm name; display only).
    pub name: String,
    pub version: String,
    /// The package also has extensions or themes, which PiDroid does not import.
    pub ignored_parts: bool,
    /// In path order.
    pub skills: Vec<UiPackageSkill>,
    /// In path order.
    pub prompts: Vec<UiPackagePrompt>,
    pub skipped: Vec<UiSkippedItem>,
}

/// One skill of a [`UiPackageReview`]: Import writes it to `/files/skills/<name>`, reviewed
/// and on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPackageSkill {
    pub name: String,
    pub description: String,
    /// The start of `SKILL.md`.
    pub skill_md: UiTextPreview,
    /// Every file, in path order.
    pub files: Vec<UiSkillFile>,
}

/// One prompt of a [`UiPackageReview`]: Import writes it to `/files/prompts/<name>.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPackagePrompt {
    pub name: String,
    /// The start of the file.
    pub text: UiTextPreview,
}

/// An item of a package that is not imported, and why (Rust's text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSkippedItem {
    /// A skill's folder or a prompt's file in the package, or a manifest entry.
    pub item: String,
    pub reason: String,
}

/// How Import went for one item of a package (the screen shows `Imported`, or `Failed:
/// <error>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiImportResult {
    /// `skill` or `prompt`.
    pub kind: String,
    pub name: String,
    /// Why it was not written; `None` when it was imported.
    pub error: Option<String>,
}

/// One file of a [`UiSkillReview`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UiSkillFile {
    /// Relative to the skill's folder, `/`-separated.
    pub path: String,
    pub bytes: i64,
}

/// One MCP server for Settings → MCP servers. The token is never here: only whether
/// one is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiMcpServer {
    pub name: String,
    pub url: String,
    pub description: String,
    pub on: bool,
    /// "On my local network".
    pub local_network: bool,
    /// The server page's "Allow read-only tools without asking" (off for a new server; turned
    /// off by Rust when the server changes what it reported).
    pub read_only_auto: bool,
    /// The header the token goes in (`authorization`, or a custom one); `None` when the server
    /// takes no token.
    pub auth_header: Option<String>,
    /// The token (secret `mcp-<name>`) is stored; for `oauth`, a sign-in with an access token.
    pub has_token: bool,
    /// How the server authenticates: `none`, `token`, `oauth` (it signs in) or `anytype` (the
    /// Anytype bridge, which the add and edit sheet never offers).
    pub auth_kind: String,
    /// An `oauth` server's pre-registered client id; `None` otherwise.
    pub client_id: Option<String>,
    /// The host the user confirmed for a stored sign-in (the sign-in page's, as the confirm
    /// sheet showed it, with any port): `Signed in at <host>`. `None` without a sign-in.
    pub auth_host: Option<String>,
    /// While `state` is `sign-in-needed`: `sign-in`, `sign-in-again` or `more-access` (P6).
    pub sign_in_need: Option<String>,
    /// `off`, `token-needed`, `sign-in-needed`, `stopped` (no agent runs), or the running
    /// runtime's connection: `connecting`, `connected` or `failed`.
    pub state: String,
    /// Why the server is not reachable, while `failed` (the runtime's text: untrusted, cut at 300
    /// characters and cleaned).
    pub error: Option<String>,
    /// The tools the server listed, as Rust observed its last `tools/list` answer.
    pub tools: Vec<UiMcpTool>,
    /// The tools the server marks read-only: those "Allow read-only tools without asking"
    /// covers.
    pub read_only_tools: Vec<String>,
    /// The server's instructions, as Rust observed its last `initialize` answer (untrusted
    /// plain text: cut at 8 KiB, card-unsafe characters but line breaks replaced); `None` when
    /// it sent none or none was read.
    pub instructions: Option<String>,
    /// Characters of the instructions cut.
    pub instructions_more: u32,
    /// Tools left out because their names are not supported.
    pub skipped: u32,
    /// The digest of the tools and instructions shown here ([`crate::mcp::McpPins::digest`]);
    /// the page sends it back with "Allow read-only tools without asking"
    /// ([`super::set_mcp_read_only_auto`]). `None` before a tool list and a handshake were read.
    pub shown: Option<String>,
    /// `http` (a URL and an optional token) or `anytype` (Anytype's local bridge).
    pub kind: String,
    /// The Anytype app's package; `None` for `http`.
    pub package: Option<String>,
    /// The Anytype tier (`small`, `large` or `full`); `None` for `http`.
    pub tier: Option<String>,
    /// The Anytype link's state (`idle`, `connecting`, `ready`, `reconnecting`,
    /// `approval-needed`, `not-signed-in`, `not-installed`, `untrusted` or `failed`); `None` for
    /// `http`.
    pub anytype_state: Option<String>,
    /// The line Settings shows for that state; `None` for `http`.
    pub anytype_line: Option<String>,
}

/// The Anytype bridge apps installed ([`crate::app::App::anytype_find`]), by package: those
/// signed by a build PiDroid trusts, and those that offer the bridge but are not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAnytypeFind {
    pub trusted: Vec<String>,
    pub untrusted: Vec<String>,
}

/// One tool of an MCP server. Name, title and description are the server's (untrusted plain
/// text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiMcpTool {
    pub name: String,
    /// Cut to 256 characters; `title_more` characters were cut.
    pub title: String,
    pub title_more: u32,
    /// Cut to 256 characters; `description_more` characters were cut.
    pub description: String,
    pub description_more: u32,
    /// It runs without asking now: the server marks it read-only, "Allow read-only tools
    /// without asking" is on, and the tool and the instructions match their pins.
    pub auto_allowed: bool,
}

/// An MCP server as the add or edit sheet saves it ([`crate::app::App::save_mcp_server`]).
#[derive(Clone, PartialEq, Eq)]
pub struct UiMcpServerInput {
    /// The server edited (its name cannot change); `None` adds one.
    pub original_name: Option<String>,
    pub name: String,
    pub url: String,
    pub description: String,
    pub on: bool,
    pub local_network: bool,
    /// The sheet's Authentication: `none`, `token` or `oauth` (sign in).
    pub auth_kind: String,
    /// The token header; `None` or empty: `authorization` (sent as `Bearer <token>`).
    pub auth_header: Option<String>,
    /// For `oauth`: a client id registered with the server's authorization server; `None` or
    /// empty: PiDroid identifies itself.
    pub client_id: Option<String>,
    /// A new token (`token` only); `None` keeps the saved one.
    pub token: Option<String>,
    /// Removes the saved token or sign-in.
    pub clear_token: bool,
}

/// The Anytype server as the add or edit sheet saves it
/// ([`crate::app::App::save_anytype_server`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAnytypeServerInput {
    /// The server edited (its name cannot change); `None` adds it.
    pub original_name: Option<String>,
    pub name: String,
    pub description: String,
    pub on: bool,
    /// The Anytype app's package (`io.anytype.app`).
    pub package: String,
    /// `small`, `large` or `full`.
    pub tier: String,
}

impl std::fmt::Debug for UiMcpServerInput {
    /// Never shows the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiMcpServerInput")
            .field("original_name", &self.original_name)
            .field("name", &self.name)
            .field("url", &self.url)
            .field("on", &self.on)
            .field("local_network", &self.local_network)
            .field("auth_kind", &self.auth_kind)
            .field("auth_header", &self.auth_header)
            .field("client_id", &self.client_id)
            .field("token", &self.token.as_ref().map(|_| "<token>"))
            .field("clear_token", &self.clear_token)
            .finish_non_exhaustive()
    }
}

/// A started sign-in: Kotlin opens `url`. The URL holds `state` and the PKCE
/// challenge, never the verifier; it is never logged.
#[derive(Clone, PartialEq, Eq)]
pub struct UiSignIn {
    pub id: String,
    pub url: String,
    /// The provider's name, or the MCP server's.
    pub provider_name: String,
    /// The method row's label, e.g. `Sign in with ChatGPT`; `Sign in` for an MCP server.
    pub method_label: String,
    /// When the sign-in times out, in ms since the Unix epoch.
    pub expires_at_ms: i64,
    /// An MCP sign-in's authorize URL host, as an approval card shows hosts (punycode for any
    /// non-ASCII name), for `Sign in to <server> at <host>?` (D8); `None` for a provider.
    pub auth_host: Option<String>,
}

impl std::fmt::Debug for UiSignIn {
    /// Never shows the URL.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiSignIn")
            .field("id", &self.id)
            .field("url", &"<redacted>")
            .field("provider_name", &self.provider_name)
            .field("method_label", &self.method_label)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("auth_host", &self.auth_host)
            .finish()
    }
}

impl From<crate::signin::session::SignInStart> for UiSignIn {
    fn from(s: crate::signin::session::SignInStart) -> Self {
        Self {
            id: s.id,
            url: s.url,
            provider_name: s.provider_name,
            method_label: s.method_label,
            expires_at_ms: s.expires_at_ms,
            auth_host: s.auth_host,
        }
    }
}

/// Where a sign-in stands (a unit enum: the bridge has no data enums).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiSignInPhase {
    Waiting,
    Exchanging,
    Done,
    Failed,
    Cancelled,
    TimedOut,
}

/// A sign-in's phase and its Rust-worded message (`None` while it is still running).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSignInState {
    pub phase: UiSignInPhase,
    /// `Signed in to <provider>.`, `Sign-in cancelled.`, `Sign-in failed: <reason>` (also for a
    /// timeout); `None` for `Waiting` and `Exchanging`.
    pub message: Option<String>,
}

impl UiSignInState {
    /// Whether the sign-in has ended.
    pub(crate) fn is_terminal(&self) -> bool {
        !matches!(
            self.phase,
            UiSignInPhase::Waiting | UiSignInPhase::Exchanging
        )
    }
}

impl From<crate::signin::session::SignInState> for UiSignInState {
    fn from(s: crate::signin::session::SignInState) -> Self {
        use crate::signin::session::SignInState as S;
        let (phase, message) = match s {
            S::Waiting => (UiSignInPhase::Waiting, None),
            S::Exchanging => (UiSignInPhase::Exchanging, None),
            S::Done { provider } => (
                UiSignInPhase::Done,
                Some(format!("Signed in to {provider}.")),
            ),
            S::Failed { reason } => (UiSignInPhase::Failed, Some(reason)),
            S::Cancelled => (UiSignInPhase::Cancelled, Some("Sign-in cancelled.".into())),
            S::TimedOut => (
                UiSignInPhase::TimedOut,
                Some("Sign-in failed: timed out".into()),
            ),
        };
        Self { phase, message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signin::session::SignInState as S;

    #[test]
    fn ui_sign_in_state_messages() {
        let cases = [
            (S::Waiting, UiSignInPhase::Waiting, None),
            (S::Exchanging, UiSignInPhase::Exchanging, None),
            (
                S::Done {
                    provider: "OpenAI".into(),
                },
                UiSignInPhase::Done,
                Some("Signed in to OpenAI."),
            ),
            (
                S::Failed {
                    reason: "Sign-in failed: no browser".into(),
                },
                UiSignInPhase::Failed,
                Some("Sign-in failed: no browser"),
            ),
            (
                S::Cancelled,
                UiSignInPhase::Cancelled,
                Some("Sign-in cancelled."),
            ),
            (
                S::TimedOut,
                UiSignInPhase::TimedOut,
                Some("Sign-in failed: timed out"),
            ),
        ];
        for (state, phase, message) in cases {
            let terminal = state.is_terminal();
            let ui = UiSignInState::from(state);
            assert_eq!(ui.phase, phase);
            assert_eq!(ui.message.as_deref(), message);
            assert_eq!(ui.is_terminal(), terminal);
        }
    }
}

/// Where the load of PiDroid's JavaScript is ([`crate::jsbuild`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiJsBuildState {
    /// Not building: the last load finished, or none started.
    Idle,
    /// Loading; [`UiJsBuildStatus::phase`] says which step.
    Building,
    /// The load failed; [`UiJsBuildStatus::message`] is why.
    Failed,
}

/// The load of PiDroid's JavaScript as the first-build screen shows it: `Idle`,
/// `Building{phase}` or `Failed{message, retryable}`, as one record (frb's enums with fields
/// need generated Dart classes this app does not use).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiJsBuildStatus {
    pub state: UiJsBuildState,
    /// While `Building`: `checking`, `bundling` or `compiling`; empty otherwise.
    pub phase: String,
    /// While `Failed`: trusted Rust text for the user; empty otherwise.
    pub message: String,
    /// While `Failed`: whether trying again can help; `false` otherwise.
    pub retryable: bool,
}

impl From<&crate::jsbuild::JsStatus> for UiJsBuildStatus {
    fn from(s: &crate::jsbuild::JsStatus) -> Self {
        use crate::jsbuild::JsStatus;
        let (state, phase, message, retryable) = match s {
            JsStatus::Idle => (UiJsBuildState::Idle, "", String::new(), false),
            JsStatus::Building(p) => (UiJsBuildState::Building, p.text(), String::new(), false),
            JsStatus::Failed { message, retryable } => {
                (UiJsBuildState::Failed, "", message.clone(), *retryable)
            }
        };
        Self {
            state,
            phase: phase.into(),
            message,
            retryable,
        }
    }
}

/// What one conversation's composer holds and has not sent (`crate::ui::drafts`). The default is an empty draft.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiDraft {
    pub text: String,
    pub attachments: Vec<UiDraftAttachment>,
    /// The skill chosen in the picker.
    pub skill: Option<String>,
    /// The prompt template chosen in the `/` sheet, and its argument hint.
    pub template: Option<String>,
    pub template_hint: Option<String>,
}

/// A file staged in a draft: its name, the path [`import_attachment`](super::import_attachment) returned and the
/// picker's type. `policy.db` keeps these (`composer_drafts.attachments_json`), so a new field needs
/// `#[serde(default)]` to read a released build's row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiDraftAttachment {
    pub name: String,
    pub vfs_path: String,
    pub mime: String,
}
