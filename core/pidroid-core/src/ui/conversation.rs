//! The conversation feed (plan 1c Task 3): the runtime pushes its view of the selected
//! conversation through host function `ui_conversation` (`runtime-js/src/ui-feed.ts`), each push
//! naming its conversation (plan 1d Task 10). Rust
//! parses it strictly, caps every field (the authority; the runtime caps first too, ruling R1),
//! merges the window into the entries it holds ([`ConvHolder`]) and assembles the items the UI
//! shows, tool calls joined to their results.
//!
//! The runtime is untrusted: a push only changes what the conversation view shows. It never
//! touches the broker, grants or approvals.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use crate::host_args::{self, lenient};
use crate::models::{clean_model_name, valid_model_id, THINKING_LEVELS};
use crate::ui::inbox::{MODEL_UNAVAILABLE_ROW, NO_PROVIDER_ROW, SKIPPED_ROW};
use crate::vfs::path::check_folder;

/// `Number.MAX_SAFE_INTEGER`: the most a runtime-reported `truncatedBytes` counts for.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
use crate::broker::capability::card_unsafe;
use crate::ui::api::types::{
    UiChatAgent, UiConversation, UiConversationHit, UiConversationMatch, UiConversationMatches,
    UiConversationMeta, UiConversationSearch, UiEntryText, UiExchange, UiExchangeAnswer,
    UiExchangeField, UiItem, UiItemKind, UiLive, UiRunOutcome, UiRunRow, UiSlot, UiToolCall,
    UiWaiting, UiWaitingState,
};

/// Longest text field, in UTF-8 bytes; longer text is cut at a character boundary.
pub const MAX_UI_TEXT: usize = 256 * 1024;
/// Longest serialized `args`/`details`; larger ones are dropped.
pub const MAX_UI_JSON: usize = 64 * 1024;
/// Most entries in one push or page; more is refused `LimitExceeded`.
pub const MAX_PUSH_ENTRIES: usize = 200;
/// Most entries the app holds: the size of the window on a conversation, not a limit on its
/// history, which pages in from either end. It bounds the app's memory and what one snapshot
/// copies to the UI: assembling a snapshot of 1,000 entries taking 16 MiB is about 8 ms on a
/// desktop (release build).
pub const MAX_HELD: usize = 1_000;
/// Most bytes the held entries may take, counted once per entry ([`FeedEntry::held_bytes`]):
/// the window's other bound, as [`MAX_HELD`].
pub const MAX_HELD_BYTES: usize = 16 * 1024 * 1024;
/// Most items one [`UiConversation`] carries before "Show older messages" shows more: every commit
/// copies the snapshot (the watch, the pump, frb's encoding), so it shows only the newest held
/// entries. Older held entries stay held and show on "Show older messages".
pub const MAX_SNAPSHOT_ITEMS: usize = 200;
/// Most bytes ([`FeedEntry::held_bytes`]) of the entries one [`UiConversation`] shows before
/// "Show older messages" shows more.
pub const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;
/// Entries one "Show older messages" asks for.
pub const EARLIER_PAGE: usize = 50;
/// Most live tool slots in one push; more is refused `LimitExceeded`.
pub const MAX_SLOTS: usize = 64;
/// Most nested task ids of one live slot; more is refused `LimitExceeded`.
pub const MAX_NESTED_TASKS: usize = 128;
/// Most tool calls in one assistant entry; more is refused `LimitExceeded`.
pub const MAX_TOOL_CALLS: usize = 128;
/// Longest call id, tool name, task id or status, in UTF-8 bytes; longer ones are cut.
pub const MAX_UI_ID: usize = 256;
/// Most digits of an entry id (a Durable entry id: a safe integer in decimal).
const MAX_ENTRY_ID_DIGITS: usize = 16;
/// Longest conversation title, in UTF-8 bytes; longer ones are cut at a character boundary.
pub const MAX_TITLE_BYTES: usize = 200;
/// A title that is empty once cleaned.
pub const DEFAULT_TITLE: &str = "New conversation";

/// A tool call of an assistant entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedToolCall {
    pub id: String,
    pub name: String,
    /// `Null` when absent (the runtime dropped it over `MAX_UI_JSON`).
    #[serde(default)]
    pub args: Value,
    /// Bytes cut or dropped from this call by the caps, counted on its own row.
    #[serde(default, rename = "truncatedBytes", deserialize_with = "truncated")]
    pub truncated_bytes: u64,
}

/// What the user answered to a tool's question.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedAnswer {
    pub fields: Vec<FeedAnswerField>,
    #[serde(default)]
    pub button: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedAnswerField {
    #[serde(default)]
    pub label: Option<String>,
    pub value: String,
}

impl FeedAnswer {
    fn texts(&self) -> impl Iterator<Item = &String> {
        self.fields
            .iter()
            .flat_map(|f| f.label.iter().chain([&f.value]))
            .chain(&self.button)
    }

    fn texts_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.fields
            .iter_mut()
            .flat_map(|f| f.label.iter_mut().chain([&mut f.value]))
            .chain(&mut self.button)
    }
}

/// One conversation entry as the runtime shapes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    tag = "role",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FeedEntry {
    User {
        id: String,
        text: String,
        /// `action` or `error` for a surface's action or error turn (plan 1d Task 16),
        /// `scheduled` for a scheduled reminder or action, `extension` for an extension's
        /// `sendUserMessage`; any other value is dropped by
        /// [`FeedEntry::cap`].
        #[serde(default)]
        origin: Option<String>,
        /// A `scheduled` reminder that fired: it starts no run.
        #[serde(default)]
        reminder: bool,
        /// A `scheduled` action delivered past its hold with no network: its run is expected
        /// to fail, and says it was skipped.
        #[serde(default)]
        skipped: bool,
        /// The extension whose `sendUserMessage` the turn is (`origin` `extension`). Cleaned
        /// and cut to 64 characters by [`FeedEntry::cap`].
        #[serde(default)]
        ext: Option<String>,
        /// The skill a composer turn invoked (plan 2d Task 4); `text` is then the typed text
        /// only. Cleaned and cut to 64 characters by [`FeedEntry::cap`].
        #[serde(default)]
        skill: Option<String>,
        /// The prompt template a composer turn was made from (plan 2f Task 2); `text` is its
        /// expansion. Cleaned and cut to 64 characters by [`FeedEntry::cap`].
        #[serde(default)]
        template: Option<String>,
        /// When it entered the conversation (Unix ms); a wrong-typed value counts as absent.
        #[serde(default, deserialize_with = "lenient")]
        at_ms: Option<u64>,
        /// Bytes cut or dropped by the caps (the runtime's, then Rust's).
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
    Assistant {
        id: String,
        text: String,
        /// The entry's reasoning: its non-redacted thinking blocks, trimmed and joined with a
        /// blank line, as pi-coding-agent shows them (`assistant-message.js` L119–141).
        #[serde(default)]
        thinking: Option<String>,
        /// Some of its reasoning was redacted by the provider (a thinking block with
        /// `redacted: true`).
        #[serde(default)]
        thinking_redacted: bool,
        tool_calls: Vec<FeedToolCall>,
        #[serde(default)]
        error: Option<String>,
        /// The task that wrote it: a request's automatic retries share one.
        #[serde(default, deserialize_with = "lenient")]
        task: Option<String>,
        /// When the response ended (Unix ms), as [`FeedEntry::User`]'s.
        #[serde(default, deserialize_with = "lenient")]
        at_ms: Option<u64>,
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
    ToolResult {
        id: String,
        call_id: String,
        name: String,
        text: String,
        #[serde(default)]
        details: Option<Value>,
        is_error: bool,
        /// The built-in stamp the runtime read from `details._pidroid` (kept when the cap
        /// drops `details`).
        #[serde(default)]
        ext: Option<String>,
        #[serde(default)]
        ver: Option<String>,
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
    /// An extension run's row (spec §5.6 "Approvals in runs"): its task id, and the command
    /// with its args, or the tapped action's name.
    Run {
        id: String,
        task_id: String,
        ext: String,
        #[serde(default)]
        command: Option<String>,
        #[serde(default)]
        args: Option<String>,
        #[serde(default)]
        action: Option<String>,
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
    /// A line of the app's own about something that happened here (a dismissed review).
    Note {
        id: String,
        text: String,
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
    /// A tool's question and what the user did with it.
    Exchange {
        id: String,
        /// Who asked, when that is more than the assistant. Cleaned by [`FeedEntry::cap`].
        #[serde(default)]
        asker: Option<String>,
        /// Markdown.
        question: String,
        /// Absent: the user dismissed the question.
        #[serde(default)]
        answer: Option<FeedAnswer>,
        /// When the user answered (Unix ms), as [`FeedEntry::User`]'s.
        #[serde(default, deserialize_with = "lenient")]
        at_ms: Option<u64>,
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
    /// How the run of task `task_id` ended, when it did not succeed. It makes no item: the
    /// run's row shows it.
    RunEnd {
        id: String,
        task_id: String,
        outcome: UiRunOutcome,
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
}

/// One tool call of the current round, live.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedSlot {
    pub call_id: String,
    #[serde(default)]
    pub task_id: Option<String>,
    /// The task ids of the call's unfinished nested descendants (plan 2c Task 8).
    #[serde(default)]
    pub nested_task_ids: Vec<String>,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub details: Option<Value>,
    /// As [`FeedEntry::ToolResult`]'s.
    #[serde(default)]
    pub ext: Option<String>,
    #[serde(default)]
    pub ver: Option<String>,
    #[serde(default, deserialize_with = "truncated")]
    pub truncated_bytes: u64,
}

/// The conversation's live state as the runtime shapes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedLive {
    pub busy: bool,
    #[serde(default)]
    pub streaming: Option<String>,
    /// The streaming partial's reasoning, joined as [`FeedEntry::Assistant`]'s `thinking`.
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub retry_at: Option<f64>,
    #[serde(default)]
    pub failure: Option<String>,
    pub slots: Vec<FeedSlot>,
    #[serde(default)]
    pub agent: Option<FeedAgent>,
    #[serde(default)]
    pub waiting: Vec<FeedSend>,
}

/// A composer send not yet in the transcript, as the runtime shapes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedSend {
    pub id: String,
    pub state: FeedSendState,
    pub text: String,
    pub attachments: Vec<String>,
    #[serde(default)]
    pub skill: Option<String>,
    #[serde(default)]
    pub template: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FeedSendState {
    Waiting,
    NotSent,
    Returned,
}

/// The shown conversation's model and context use as the runtime shapes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedAgent {
    /// The provider id `pi.agent` names (untrusted: shown only by the name Rust resolves).
    #[serde(default)]
    pub provider: String,
    /// Rust's: the provider's display name when the id is a shipped built-in's or a saved
    /// custom provider's ([`crate::providers::registry::Registry::name`]); never from the runtime.
    #[serde(skip)]
    pub provider_name: Option<String>,
    pub model_id: String,
    pub model_name: String,
    pub thinking_level: String,
    /// A wrong-typed or negative value counts as absent.
    #[serde(default, deserialize_with = "lenient")]
    pub context_tokens: Option<u64>,
    #[serde(default, deserialize_with = "lenient")]
    pub context_window: Option<u64>,
    #[serde(default, deserialize_with = "lenient")]
    pub images: Option<bool>,
    /// `pi.agent`'s `cwd` (untrusted: shown only when [`check_folder`] passes it).
    #[serde(default)]
    pub folder: Option<String>,
}

/// One parsed, capped `ui_conversation` call.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiPush {
    /// The conversation the push shows (a decimal Durable conversation id).
    #[serde(rename = "conversationId")]
    pub conversation_id: String,
    /// The newest message entry before the window; `None` when the window starts the
    /// conversation.
    pub before: Option<String>,
    /// The window's entries, oldest first; absent when unchanged since the last push. Shared,
    /// so a live-only push can carry the previous window on without copying it.
    #[serde(default, deserialize_with = "shared_entries")]
    pub entries: Option<Arc<Vec<FeedEntry>>>,
    /// Ids of entries the feed no longer shows, to drop from what is held: a window that
    /// leaves an entry out does not remove it.
    #[serde(default)]
    pub stale: Vec<String>,
    pub live: FeedLive,
}

/// A runtime-reported `truncatedBytes`: a wrong-typed value counts as 0, and a value past
/// `Number.MAX_SAFE_INTEGER` counts as that.
fn truncated<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    lenient::<D, u64>(d).map(|n| n.min(MAX_SAFE_INTEGER))
}

fn shared_entries<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Arc<Vec<FeedEntry>>>, D::Error> {
    Option::<Vec<FeedEntry>>::deserialize(d).map(|o| o.map(Arc::new))
}

/// A page of [`crate::agent::Agent::entries_before`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FeedPage {
    pub entries: Vec<FeedEntry>,
    pub more: bool,
}

impl UiPush {
    /// Parses `ui_conversation` arguments: unknown fields are refused, more than
    /// [`MAX_PUSH_ENTRIES`] entries is `LimitExceeded`, and every field is capped.
    pub(crate) fn parse(json: &str) -> Result<Self, String> {
        let bad = |e: serde_json::Error| format!("BadHandle: bad ui_conversation arguments: {e}");
        let v: Value = serde_json::from_str(json).map_err(bad)?;
        // Counted before anything is deserialized.
        check_counts(&v)?;
        if let Some(n) = v["stale"].as_array().map(Vec::len) {
            if n > MAX_PUSH_ENTRIES {
                return Err(format!(
                    "LimitExceeded: {n} stale ids; one push carries at most {MAX_PUSH_ENTRIES}"
                ));
            }
        }
        if let Some(slots) = v["live"]["slots"].as_array() {
            let n = slots.len();
            if n > MAX_SLOTS {
                return Err(format!(
                    "LimitExceeded: {n} slots; one push carries at most {MAX_SLOTS}"
                ));
            }
            for s in slots {
                if let Some(n) = s["nestedTaskIds"].as_array().map(Vec::len) {
                    if n > MAX_NESTED_TASKS {
                        return Err(format!(
                            "LimitExceeded: {n} nested task ids; one slot carries at most {MAX_NESTED_TASKS}"
                        ));
                    }
                }
            }
        }
        let mut push: Self = host_args::parse(&v).map_err(bad)?;
        if !valid_conversation_id(&push.conversation_id) {
            return Err(format!(
                "BadHandle: conversation id {:?} is not a decimal conversation id",
                cut_for_error(&push.conversation_id)
            ));
        }
        for id in push.before.iter().chain(&push.stale) {
            check_entry_id(id)?;
        }
        // Just parsed, so not shared yet.
        let entries = push.entries.as_mut().and_then(Arc::get_mut);
        for e in entries.into_iter().flatten() {
            check_entry_id(e.id())?;
            e.cap();
        }
        push.live.cap();
        Ok(push)
    }
}

impl FeedPage {
    /// Parses an `entriesBefore` result as [`UiPush::parse`] does its entries.
    pub(crate) fn parse(v: &Value) -> Result<Self, String> {
        check_counts(v)?;
        let mut page: Self = host_args::parse(v).map_err(|e| format!("entriesBefore: {e}"))?;
        for e in &mut page.entries {
            check_entry_id(e.id())?;
            e.cap();
        }
        Ok(page)
    }
}

/// One row of a `ui_conversations` push.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConversationRow {
    id: String,
    title: String,
    created_ms: i64,
    updated_ms: i64,
    pinned: bool,
    /// Sent for an archived row only.
    #[serde(default)]
    archived: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConversationsPush {
    items: Vec<ConversationRow>,
}

/// The `UiLive::failure` of a failed run whose row says why: the UI offers Retry and adds no line.
const IN_ROW: &str = "no_provider";

/// Durable's `no_model` detail for a conversation with no model at all.
const NO_MODEL_CONFIGURED: &str = "No model is configured";

/// How pi-ai's error for a request to a provider without auth starts (`dist/models.js`).
const NOT_CONFIGURED: &str = "Provider is not configured: ";

/// The user-side turn an answer belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn<'a> {
    Other,
    Scheduled,
    /// A scheduled one skipped for want of a network, while nothing but the failed requests of
    /// its first generation (`Some` once one failed) has answered it.
    Skipped(Option<Option<&'a str>>),
}

impl<'a> Turn<'a> {
    fn of(origin: Option<&str>, skipped: bool) -> Self {
        match (origin, skipped) {
            (Some("scheduled"), true) => Turn::Skipped(None),
            (Some("scheduled"), false) => Turn::Scheduled,
            _ => Turn::Other,
        }
    }

    /// Takes in the turn's next assistant entry. Returns whether its error is one of the
    /// skipped run's. An answer, or a failure of a later run (a Retry), ends that.
    fn answered(&mut self, error: bool, task: Option<&'a str>) -> bool {
        let Turn::Skipped(first) = *self else {
            return false;
        };
        if error && first.is_none_or(|t| t == task) {
            *self = Turn::Skipped(Some(task));
            return true;
        }
        *self = Turn::Scheduled;
        false
    }
}

/// The newest user-side turn of `entries`. A reminder that fired starts no run, so it is no
/// turn. The turn is as the answers after it left it ([`Turn::answered`]).
fn last_turn(entries: &[FeedEntry]) -> Turn<'_> {
    let is_turn = |e: &FeedEntry| {
        matches!(
            e,
            FeedEntry::User {
                reminder: false,
                ..
            }
        )
    };
    let Some(at) = entries.iter().rposition(is_turn) else {
        return Turn::Other;
    };
    let mut turn = match &entries[at] {
        FeedEntry::User {
            origin, skipped, ..
        } => Turn::of(origin.as_deref(), *skipped),
        _ => Turn::Other,
    };
    for e in &entries[at + 1..] {
        if let FeedEntry::Assistant { error, task, .. } = e {
            turn.answered(error.is_some(), task.as_deref());
        }
    }
    turn
}

/// `s`'s first 64 characters, for an error text.
fn cut_for_error(s: &str) -> String {
    s.chars().take(64).collect()
}

/// A runtime-reported title as the UI may show it (F14): card-unsafe characters (controls, line
/// breaks, bidi and other format characters, line and paragraph separators) removed, trimmed,
/// cut to [`MAX_TITLE_BYTES`] at a character boundary; [`DEFAULT_TITLE`] when nothing is left.
pub(crate) fn clean_title(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars().filter(|c| !card_unsafe(*c)) {
        if out.len() + c.len_utf8() > MAX_TITLE_BYTES {
            break;
        }
        out.push(c);
    }
    let t = out.trim();
    if t.is_empty() {
        DEFAULT_TITLE.to_owned()
    } else {
        t.to_owned()
    }
}

/// The most hits of one search, matches of one page, and bytes of one excerpt.
const MAX_SEARCH_HITS: usize = 50;
const MAX_MATCH_PAGE: usize = 20;
const MAX_EXCERPT_BYTES: usize = 1000;

/// The `{who, excerpt, entryId}` of a matching message: `None` for a malformed speaker or entry
/// id. The excerpt loses card-unsafe characters and is cut to [`MAX_EXCERPT_BYTES`].
fn parse_match(v: &Value) -> Option<UiConversationMatch> {
    let who = v["who"]
        .as_str()
        .filter(|w| matches!(*w, "user" | "assistant"))?;
    let mut excerpt = String::new();
    for c in v["excerpt"].as_str()?.chars().filter(|c| !card_unsafe(*c)) {
        if excerpt.len() + c.len_utf8() > MAX_EXCERPT_BYTES {
            break;
        }
        excerpt.push(c);
    }
    let entry_id = v["entryId"].as_str().filter(|e| valid_entry_id(e))?;
    Some(UiConversationMatch {
        who: who.to_owned(),
        excerpt,
        entry_id: entry_id.to_owned(),
    })
}

/// Parses `searchConversations`'s `{hits: [{id, who, excerpt, entryId, others, uncounted}],
/// partial}`: hits past twice [`MAX_SEARCH_HITS`] (the runtime's limit, once for title matches and
/// once for the others) are dropped (and reported as `partial`), and a
/// malformed one is an error ([`parse_match`]).
pub(crate) fn parse_search(v: &Value) -> Result<UiConversationSearch, String> {
    let bad = || format!("searchConversations: {}", cut_for_error(&v.to_string()));
    let all = v["hits"].as_array().ok_or_else(bad)?;
    let mut hits = Vec::new();
    for hit in all.iter().take(2 * MAX_SEARCH_HITS) {
        let id = hit["id"]
            .as_str()
            .filter(|id| valid_conversation_id(id))
            .ok_or_else(bad)?;
        let UiConversationMatch {
            who,
            excerpt,
            entry_id,
        } = parse_match(hit).ok_or_else(bad)?;
        hits.push(UiConversationHit {
            id: id.to_owned(),
            who,
            excerpt,
            entry_id,
            others: hit["others"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(bad)?,
            uncounted: hit["uncounted"].as_bool().ok_or_else(bad)?,
        });
    }
    Ok(UiConversationSearch {
        hits,
        partial: v["partial"].as_bool().ok_or_else(bad)? || all.len() > 2 * MAX_SEARCH_HITS,
    })
}

/// Parses `conversationMatches`'s `{matches: [{who, excerpt, entryId}], next?}`: more than
/// [`MAX_MATCH_PAGE`] matches, or a malformed one or `next`, is an error.
pub(crate) fn parse_matches(v: &Value) -> Result<UiConversationMatches, String> {
    let bad = || format!("conversationMatches: {}", cut_for_error(&v.to_string()));
    let all = v["matches"]
        .as_array()
        .filter(|all| all.len() <= MAX_MATCH_PAGE)
        .ok_or_else(bad)?;
    let matches = all
        .iter()
        .map(|m| parse_match(m).ok_or_else(bad))
        .collect::<Result<_, _>>()?;
    let next = match &v["next"] {
        Value::Null => None,
        n => Some(n.as_str().filter(|e| valid_entry_id(e)).ok_or_else(bad)?),
    };
    Ok(UiConversationMatches {
        matches,
        next: next.map(str::to_owned),
    })
}

/// The most bytes of one piece of [`parse_entry_text`]: 64 Ki UTF-16 units take at most this.
const MAX_PIECE_BYTES: usize = 3 * 64 * 1024;

/// Parses `entryText`'s `{text, next?}` for the piece asked for at `offset`: a piece over
/// [`MAX_PIECE_BYTES`], or a `next` that does not move on, is an error.
pub(crate) fn parse_entry_text(v: &Value, offset: i64) -> Result<UiEntryText, String> {
    let bad = || format!("entryText: {}", cut_for_error(&v.to_string()));
    let text = v["text"]
        .as_str()
        .filter(|t| t.len() <= MAX_PIECE_BYTES)
        .ok_or_else(bad)?;
    let next = match &v["next"] {
        Value::Null => None,
        n => Some(n.as_i64().filter(|n| *n > offset).ok_or_else(bad)?),
    };
    Ok(UiEntryText {
        text: text.to_owned(),
        next,
    })
}

/// Parses `ui_conversations` arguments `{items: [{id, title, createdMs, updatedMs, pinned,
/// archived?}]}`:
/// unknown fields are refused, a malformed id is `BadHandle`, titles are cleaned
/// ([`clean_title`]) and a repeated id keeps its first row. Sorted pinned first, then the most
/// recently updated (then the newest id).
pub(crate) fn parse_conversations(json: &str) -> Result<Vec<UiConversationMeta>, String> {
    let bad = |e: serde_json::Error| format!("BadHandle: bad ui_conversations arguments: {e}");
    let v: Value = serde_json::from_str(json).map_err(bad)?;
    let push: ConversationsPush = host_args::parse(&v).map_err(bad)?;
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(push.items.len());
    for row in push.items {
        if !valid_conversation_id(&row.id) {
            return Err(format!(
                "BadHandle: conversation id {:?} is not a decimal conversation id",
                cut_for_error(&row.id)
            ));
        }
        if !seen.insert(row.id.clone()) {
            continue;
        }
        out.push(UiConversationMeta {
            title: clean_title(&row.title),
            id: row.id,
            created_ms: row.created_ms,
            updated_ms: row.updated_ms,
            pinned: row.pinned,
            archived: row.archived,
            waiting: false,
        });
    }
    let num = |id: &str| id.parse::<u64>().unwrap_or(0);
    out.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then(b.updated_ms.cmp(&a.updated_ms))
            .then(num(&b.id).cmp(&num(&a.id)))
    });
    Ok(out)
}

/// Refuses more than [`MAX_PUSH_ENTRIES`] entries in `v["entries"]`, or more than
/// [`MAX_TOOL_CALLS`] tool calls in one of them, with `LimitExceeded`.
fn check_counts(v: &Value) -> Result<(), String> {
    let Some(entries) = v["entries"].as_array() else {
        return Ok(());
    };
    let n = entries.len();
    if n > MAX_PUSH_ENTRIES {
        return Err(format!(
            "LimitExceeded: {n} entries; one push or page carries at most {MAX_PUSH_ENTRIES}"
        ));
    }
    for e in entries {
        if let Some(n) = e["toolCalls"].as_array().map(Vec::len) {
            if n > MAX_TOOL_CALLS {
                return Err(format!(
                    "LimitExceeded: {n} tool calls; one entry carries at most {MAX_TOOL_CALLS}"
                ));
            }
        }
    }
    Ok(())
}

/// Whether `id` can be a Durable entry id: a decimal safe integer.
pub(crate) fn valid_entry_id(id: &str) -> bool {
    (1..=MAX_ENTRY_ID_DIGITS).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_digit())
        && id.parse::<u64>().is_ok_and(|n| n <= MAX_SAFE_INTEGER)
}

/// Durable's root conversation (`ROOT_CONVERSATION_ID`): a hidden system conversation that is
/// never listed, selected or submitted to (owner 2026-11-28, plan 2a Task 0).
pub(crate) const ROOT_CONVERSATION_ID: &str = "1";

/// Whether `id` can be a Durable conversation id: a positive decimal safe integer, written as
/// JavaScript's `String(n)` writes it (no sign, no leading zero).
pub(crate) fn valid_conversation_id(id: &str) -> bool {
    valid_entry_id(id) && !id.starts_with('0')
}

/// Whether `id` can be a conversation the user sees: a conversation id ([`valid_conversation_id`])
/// other than root's.
pub(crate) fn visible_conversation_id(id: &str) -> bool {
    valid_conversation_id(id) && id != ROOT_CONVERSATION_ID
}

fn check_entry_id(id: &str) -> Result<(), String> {
    if valid_entry_id(id) {
        Ok(())
    } else {
        Err(format!(
            "BadHandle: entry id {id:?} is not a decimal entry id"
        ))
    }
}

/// Cuts `s` to `max` bytes at a character boundary, adding the cut bytes to `cut`.
fn cap_to(s: &mut String, max: usize, cut: &mut u64) {
    if s.len() > max {
        let end = s.floor_char_boundary(max);
        *cut = cut.saturating_add((s.len() - end) as u64);
        s.truncate(end);
    }
}

/// Cuts `s` to [`MAX_UI_TEXT`] bytes.
fn cap_text(s: &mut String, cut: &mut u64) {
    cap_to(s, MAX_UI_TEXT, cut);
}

/// Cuts an id, name or status to [`MAX_UI_ID`] bytes.
fn cap_id(s: &mut String, cut: &mut u64) {
    cap_to(s, MAX_UI_ID, cut);
}

fn cap_opt_text(s: &mut Option<String>, cut: &mut u64) {
    if let Some(s) = s {
        cap_text(s, cut);
    }
}

/// Drops `v` (to `Null`) when its JSON is over [`MAX_UI_JSON`] bytes, adding them to `cut`.
fn cap_json(v: &mut Value, cut: &mut u64) {
    if v.is_null() {
        return;
    }
    let n = serde_json::to_string(v).map_or(usize::MAX, |s| s.len());
    if n > MAX_UI_JSON {
        *cut = cut.saturating_add(n as u64);
        *v = Value::Null;
    }
}

fn cap_opt_id(s: &mut Option<String>, cut: &mut u64) {
    if let Some(s) = s {
        cap_id(s, cut);
    }
}

fn cap_opt_json(v: &mut Option<Value>, cut: &mut u64) {
    if let Some(x) = v {
        cap_json(x, cut);
        if x.is_null() {
            *v = None;
        }
    }
}

/// `v` as JSON text; `None` for `Null`.
fn json_text(v: &Value) -> Option<String> {
    (!v.is_null()).then(|| v.to_string())
}

/// The length of `v` as JSON text, without building it; 0 for `Null`.
fn json_len(v: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    if v.is_null() {
        return 0;
    }
    let mut n = Count(0);
    serde_json::to_writer(&mut n, v).map_or(0, |()| n.0)
}

impl FeedEntry {
    /// What this entry counts against [`MAX_HELD_BYTES`]: its id, texts (thinking included),
    /// tool-call ids, names and arguments, and result details (JSON as text).
    pub(crate) fn held_bytes(&self) -> usize {
        match self {
            Self::User { id, text, .. } => id.len() + text.len(),
            Self::Assistant {
                id,
                text,
                thinking,
                tool_calls,
                error,
                ..
            } => {
                id.len()
                    + text.len()
                    + thinking.as_ref().map_or(0, String::len)
                    + error.as_ref().map_or(0, String::len)
                    + tool_calls
                        .iter()
                        .map(|c| c.id.len() + c.name.len() + json_len(&c.args))
                        .sum::<usize>()
            }
            Self::ToolResult {
                id,
                call_id,
                name,
                text,
                details,
                ext,
                ver,
                ..
            } => {
                id.len()
                    + call_id.len()
                    + name.len()
                    + text.len()
                    + details.as_ref().map_or(0, json_len)
                    + ext.as_ref().map_or(0, String::len)
                    + ver.as_ref().map_or(0, String::len)
            }
            Self::Run {
                id,
                task_id,
                ext,
                command,
                args,
                action,
                ..
            } => {
                id.len()
                    + task_id.len()
                    + ext.len()
                    + [command, args, action]
                        .iter()
                        .map(|s| s.as_ref().map_or(0, String::len))
                        .sum::<usize>()
            }
            Self::RunEnd { id, task_id, .. } => id.len() + task_id.len(),
            Self::Note { id, text, .. } => id.len() + text.len(),
            Self::Exchange {
                id,
                asker,
                question,
                answer,
                ..
            } => {
                let answer = answer.iter().flat_map(FeedAnswer::texts);
                let texts = asker.iter().chain([question]).chain(answer);
                id.len() + texts.map(String::len).sum::<usize>()
            }
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::User { id, .. }
            | Self::Assistant { id, .. }
            | Self::ToolResult { id, .. }
            | Self::Run { id, .. }
            | Self::RunEnd { id, .. }
            | Self::Note { id, .. }
            | Self::Exchange { id, .. } => id,
        }
    }

    fn truncated(&self) -> u64 {
        match self {
            Self::User {
                truncated_bytes, ..
            }
            | Self::Assistant {
                truncated_bytes, ..
            }
            | Self::ToolResult {
                truncated_bytes, ..
            }
            | Self::Run {
                truncated_bytes, ..
            }
            | Self::RunEnd {
                truncated_bytes, ..
            }
            | Self::Note {
                truncated_bytes, ..
            }
            | Self::Exchange {
                truncated_bytes, ..
            } => *truncated_bytes,
        }
    }

    /// Applies the caps to every field, adding the cut bytes to `truncated_bytes`. The id is
    /// checked instead ([`valid_entry_id`]).
    pub(crate) fn cap(&mut self) {
        match self {
            Self::User {
                text,
                origin,
                ext,
                skill,
                template,
                truncated_bytes: cut,
                ..
            } => {
                cap_text(text, cut);
                if !matches!(
                    origin.as_deref(),
                    None | Some("action" | "error" | "scheduled" | "extension")
                ) {
                    *origin = None;
                }
                if let Some(name) = ext {
                    *name = crate::skills::clean(name, crate::skills::MAX_NAME_CHARS);
                }
                if let Some(name) = skill {
                    *name = crate::skills::clean(name, crate::skills::MAX_NAME_CHARS);
                }
                if let Some(name) = template {
                    *name = crate::skills::clean(name, crate::skills::MAX_NAME_CHARS);
                }
            }
            Self::Assistant {
                text,
                thinking,
                tool_calls,
                error,
                truncated_bytes: cut,
                ..
            } => {
                cap_text(text, cut);
                cap_opt_text(thinking, cut);
                cap_opt_text(error, cut);
                for c in tool_calls {
                    let cut = &mut c.truncated_bytes;
                    cap_id(&mut c.id, cut);
                    cap_id(&mut c.name, cut);
                    cap_json(&mut c.args, cut);
                }
            }
            Self::ToolResult {
                call_id,
                name,
                text,
                details,
                ext,
                ver,
                truncated_bytes: cut,
                ..
            } => {
                cap_id(call_id, cut);
                cap_id(name, cut);
                cap_text(text, cut);
                cap_opt_json(details, cut);
                cap_opt_id(ext, cut);
                cap_opt_id(ver, cut);
            }
            Self::Run {
                task_id,
                ext,
                command,
                args,
                action,
                truncated_bytes: cut,
                ..
            } => {
                cap_id(task_id, cut);
                cap_id(ext, cut);
                cap_opt_id(command, cut);
                cap_opt_text(args, cut);
                cap_opt_id(action, cut);
            }
            Self::RunEnd {
                task_id,
                truncated_bytes: cut,
                ..
            } => cap_id(task_id, cut),
            Self::Note {
                text,
                truncated_bytes: cut,
                ..
            } => cap_text(text, cut),
            Self::Exchange {
                asker,
                question,
                answer,
                truncated_bytes: cut,
                ..
            } => {
                if let Some(name) = asker {
                    *name = crate::skills::clean(name, MAX_UI_ID);
                }
                cap_text(question, cut);
                for text in answer.iter_mut().flat_map(FeedAnswer::texts_mut) {
                    cap_text(text, cut);
                }
            }
        }
    }
}

impl FeedSlot {
    fn cap(&mut self) {
        let cut = &mut self.truncated_bytes;
        cap_id(&mut self.call_id, cut);
        if let Some(t) = &mut self.task_id {
            cap_id(t, cut);
        }
        for t in &mut self.nested_task_ids {
            cap_id(t, cut);
        }
        cap_id(&mut self.name, cut);
        cap_id(&mut self.status, cut);
        cap_opt_text(&mut self.output, cut);
        cap_opt_json(&mut self.details, cut);
        cap_opt_id(&mut self.ext, cut);
        cap_opt_id(&mut self.ver, cut);
    }
}

impl FeedLive {
    fn cap(&mut self) {
        let mut cut = 0;
        cap_opt_text(&mut self.streaming, &mut cut);
        cap_opt_text(&mut self.thinking, &mut cut);
        cap_opt_text(&mut self.failure, &mut cut);
        for s in &mut self.slots {
            s.cap();
        }
        // Returned ones pile up only while the composer is not taking them back.
        self.waiting.truncate(MAX_SENDS);
        for send in &mut self.waiting {
            cap_id(&mut send.id, &mut cut);
            cap_text(&mut send.text, &mut cut);
            for name in &mut send.attachments {
                cap_id(name, &mut cut);
            }
            cap_opt_text(&mut send.skill, &mut cut);
            cap_opt_text(&mut send.template, &mut cut);
        }
    }
}

/// Waiting messages one push may show.
const MAX_SENDS: usize = 100;

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The agent stats as the UI shows them; `None` for an invalid model id or level. The provider
/// and its name are empty unless Rust resolved the name (a provider that is gone, or an id the
/// runtime made up).
fn agent_from(a: FeedAgent) -> Option<UiChatAgent> {
    if !valid_model_id(&a.model_id) || !THINKING_LEVELS.contains(&a.thinking_level.as_str()) {
        return None;
    }
    let count = |n: u64| to_i64(n.min(MAX_SAFE_INTEGER));
    let (provider, provider_name) = match a.provider_name {
        Some(name) => (a.provider, name),
        None => (String::new(), String::new()),
    };
    Some(UiChatAgent {
        provider,
        provider_name,
        model_id: a.model_id,
        model_name: clean_model_name(&a.model_name),
        thinking_level: a.thinking_level,
        context_tokens: a.context_tokens.map(count),
        context_window: a.context_window.map(count),
        images: a.images,
        folder: a
            .folder
            .and_then(|f| check_folder(&f).ok())
            .filter(|f| f != "/workspace"),
    })
}

/// The live state as the UI shows it; caps applied.
pub(crate) fn live_from(mut feed: FeedLive) -> UiLive {
    feed.cap();
    UiLive {
        busy: feed.busy,
        streaming: feed.streaming,
        streaming_thinking: feed.thinking,
        retry_at_ms: feed
            .retry_at
            .filter(|t| t.is_finite())
            .map(|t| t.clamp(i64::MIN as f64, i64::MAX as f64) as i64),
        failure: feed.failure,
        slots: feed
            .slots
            .into_iter()
            .map(|s| UiSlot {
                call_id: s.call_id,
                task_id: s.task_id,
                nested_task_ids: s.nested_task_ids,
                name: s.name,
                status: s.status,
                output: s.output,
                details_json: s.details.as_ref().and_then(json_text),
                ext: s.ext,
                ver: s.ver,
                truncated_bytes: to_i64(s.truncated_bytes),
            })
            .collect(),
        agent: feed.agent.and_then(agent_from),
        waiting: feed
            .waiting
            .into_iter()
            .map(|s| UiWaiting {
                id: s.id,
                state: match s.state {
                    FeedSendState::Waiting => UiWaitingState::Waiting,
                    FeedSendState::NotSent => UiWaitingState::NotSent,
                    FeedSendState::Returned => UiWaitingState::Returned,
                },
                text: s.text,
                attachments: s.attachments,
                skill: s.skill,
                template: s.template,
            })
            .collect(),
        loaded: true,
    }
}

/// The window pushed last: `before` and its entries.
type Window = (Option<String>, Arc<Vec<FeedEntry>>);

/// The entries the app holds: one contiguous block of the conversation (at most [`MAX_HELD`]
/// taking at most [`MAX_HELD_BYTES`], oldest first), whether older and newer ones exist, and a
/// revision that grows on every change. The block follows the newest entry until paging back or
/// a jump moves it away (`detached`); then pushes are only recorded. Outlives agent restarts in
/// the process.
#[derive(Debug, Default)]
pub(crate) struct ConvHolder {
    entries: Vec<FeedEntry>,
    ids: HashSet<String>,
    /// The held entries' [`FeedEntry::held_bytes`], summed.
    bytes: usize,
    has_earlier: bool,
    /// Newer entries exist than the held ones.
    detached: bool,
    /// The newest window pushed with entries, taken again on the way back to the newest end.
    tail: Option<Window>,
    rev: i64,
    /// Items and bytes "Show older messages" added to the snapshot's budget
    /// ([`MAX_SNAPSHOT_ITEMS`], [`MAX_SNAPSHOT_BYTES`]); reset when the held entries are
    /// replaced.
    extra_items: usize,
    extra_bytes: usize,
}

impl ConvHolder {
    /// Makes the revision grow past `rev` (a holder put back after another was shown).
    pub fn rev_after(&mut self, rev: i64) {
        self.rev = self.rev.max(rev.saturating_add(1));
    }

    /// The revision.
    pub fn rev(&self) -> i64 {
        self.rev
    }

    /// Drops every held entry (another conversation is shown); the revision keeps growing.
    pub fn clear(&mut self) {
        *self = Self {
            rev: self.rev + 1,
            ..Self::default()
        };
    }

    /// Drops the held entries `ids` name. Returns whether any was held.
    pub fn remove(&mut self, ids: &[String]) -> bool {
        let before = self.entries.len();
        for id in ids {
            self.ids.remove(id);
        }
        if let Some((_, tail)) = &mut self.tail {
            if tail.iter().any(|e| ids.iter().any(|id| id == e.id())) {
                Arc::make_mut(tail).retain(|e| !ids.iter().any(|id| id == e.id()));
            }
        }
        self.entries.retain(|e| self.ids.contains(e.id()));
        if self.entries.len() == before {
            return false;
        }
        self.bytes = self.entries.iter().map(FeedEntry::held_bytes).sum();
        self.rev += 1;
        true
    }

    /// Merges a pushed window (`before`: the newest message entry before it). Returns whether
    /// the items changed.
    ///
    /// An empty window changes nothing while entries are held (ruling R2). With nothing held,
    /// the window is taken. A window that continues what is held (it holds a held id, or
    /// `before` is the newest held id) appends its entries after the last held one; any other
    /// (a new runtime, a stall) replaces what is held. A detached window only records it.
    pub fn merge_window(
        &mut self,
        before: Option<String>,
        entries: impl Into<Arc<Vec<FeedEntry>>>,
    ) -> bool {
        let entries = entries.into();
        if entries.is_empty() && !self.entries.is_empty() {
            return false;
        }
        if !entries.is_empty() {
            self.tail = Some((before.clone(), entries.clone()));
        }
        if self.detached && !self.entries.is_empty() {
            return false;
        }
        self.merge(before, entries.to_vec())
    }

    /// The entries of the window recorded last.
    pub fn last_window(&self) -> Option<&Arc<Vec<FeedEntry>>> {
        self.tail.as_ref().map(|(_, e)| e)
    }

    fn merge(&mut self, before: Option<String>, entries: Vec<FeedEntry>) -> bool {
        if self.entries.is_empty() {
            let has_earlier = before.is_some();
            if entries.is_empty() && has_earlier == self.has_earlier {
                return false;
            }
            self.replace(entries, has_earlier);
            return true;
        }
        let after_held = entries
            .iter()
            .rposition(|e| self.ids.contains(e.id()))
            .map(|i| i + 1);
        let newest = self.entries.last().map(FeedEntry::id);
        let start = after_held.or((before.as_deref() == newest).then_some(0));
        let Some(start) = start else {
            self.replace(entries, before.is_some());
            return true;
        };
        let mut added = false;
        for e in entries.into_iter().skip(start) {
            if self.ids.insert(e.id().to_owned()) {
                self.bytes += e.held_bytes();
                self.entries.push(e);
                added = true;
            }
        }
        if added {
            self.drop_oldest();
            self.rev += 1;
        }
        added
    }

    /// Puts a page of older entries (oldest first) before the held ones; `more`: older ones
    /// still exist. Past [`MAX_HELD`] or [`MAX_HELD_BYTES`] the newest drop, which detaches the
    /// window. Returns whether entries were added.
    pub fn prepend_page(&mut self, entries: Vec<FeedEntry>, more: bool) -> bool {
        let page = self.unheld(entries);
        if page.is_empty() {
            if self.has_earlier != more {
                self.has_earlier = more;
                self.rev += 1;
            }
            return false;
        }
        self.bytes += page.iter().map(FeedEntry::held_bytes).sum::<usize>();
        self.entries.splice(0..0, page);
        self.drop_newest(1);
        // The page is shown: the snapshot's budget grows to take it.
        self.show_from(0);
        self.has_earlier = more;
        self.rev += 1;
        true
    }

    /// Puts a page of newer entries (oldest first) after the held ones, dropping the oldest past
    /// the caps; `more`: newer ones still exist. Without more, the window is back at the newest
    /// end and takes the window recorded meanwhile. Returns whether anything changed.
    pub fn append_page(&mut self, entries: Vec<FeedEntry>, more: bool) -> bool {
        // What the snapshot shows stays shown.
        let shown = self
            .entries
            .get(self.shown_from())
            .map(|e| e.id().to_owned());
        let page = self.unheld(entries);
        let added = !page.is_empty();
        self.bytes += page.iter().map(FeedEntry::held_bytes).sum::<usize>();
        self.entries.extend(page);
        self.drop_oldest();
        let mut changed = added;
        if !more {
            changed |= self.reattach();
        }
        if let Some(id) = shown {
            let at = self.entries.iter().position(|e| e.id() == id);
            self.show_from(at.unwrap_or(0));
        }
        if changed {
            self.rev += 1;
        }
        changed
    }

    /// Follows the newest entry again, taking the window recorded meanwhile. A window that does
    /// not join what is held (the runtime paged from another state of the conversation) leaves
    /// the block detached, rather than replacing what the user is reading. Returns whether
    /// anything changed.
    fn reattach(&mut self) -> bool {
        let Some((before, tail)) = self.tail.clone() else {
            return std::mem::replace(&mut self.detached, false);
        };
        let joins =
            before.as_deref() == self.newest() || tail.iter().any(|e| self.ids.contains(e.id()));
        if !joins {
            return !std::mem::replace(&mut self.detached, true);
        }
        let was = std::mem::replace(&mut self.detached, false);
        self.merge(before, tail.to_vec()) || was
    }

    /// The entries of `page` that are not held, each once; their ids are taken.
    fn unheld(&mut self, page: Vec<FeedEntry>) -> Vec<FeedEntry> {
        page.into_iter()
            .filter(|e| self.ids.insert(e.id().to_owned()))
            .collect()
    }

    /// Goes back to the window pushed last. Returns whether the window was away from it.
    pub fn show_latest(&mut self) -> bool {
        if !self.detached {
            return false;
        }
        let Some((before, tail)) = self.tail.clone() else {
            return false;
        };
        self.replace(tail.to_vec(), before.is_some());
        true
    }

    /// Holds `entries` (a page on each side of entry `target`, oldest first) instead of what is
    /// held: `earlier` and `later`: entries exist before and after them. Past the caps, the
    /// newest entries after `target` drop first, then the oldest.
    pub fn jump(&mut self, entries: Vec<FeedEntry>, earlier: bool, later: bool, target: &str) {
        self.ids.clear();
        self.entries.clear();
        self.entries = self.unheld(entries);
        self.bytes = self.entries.iter().map(FeedEntry::held_bytes).sum();
        self.has_earlier = earlier;
        self.detached = later;
        self.extra_items = 0;
        self.extra_bytes = 0;
        let at = self
            .entries
            .iter()
            .position(|e| e.id() == target)
            .unwrap_or(0);
        self.drop_newest(at + 1);
        self.drop_oldest();
        if !later {
            self.reattach();
        }
        let at = self.entries.iter().position(|e| e.id() == target);
        self.show_from(at.unwrap_or(0));
        self.rev += 1;
    }

    /// Past the caps, drops the newest entries, keeping at least the first `keep`: the window is
    /// then detached.
    fn drop_newest(&mut self, keep: usize) {
        let mut n = self.entries.len();
        let mut bytes = self.bytes;
        while n > keep.max(1) && (n > MAX_HELD || bytes > MAX_HELD_BYTES) {
            n -= 1;
            bytes -= self.entries[n].held_bytes();
        }
        if n == self.entries.len() {
            return;
        }
        for e in self.entries.drain(n..) {
            self.ids.remove(e.id());
        }
        self.bytes = bytes;
        self.detached = true;
    }

    /// Walks the held entries newest first, calling `go(i, items, bytes)` with entry `i` and
    /// the items ([`ConvHolder::snapshot`]) and bytes ([`FeedEntry::held_bytes`]) of the
    /// entries from `i` to the newest; stops before the first entry `go` refuses (never the
    /// newest) and returns the index of the oldest one taken. A result counts one item until
    /// its call's entry is taken.
    fn walk_back(&self, mut go: impl FnMut(usize, usize, usize) -> bool) -> usize {
        let (mut items, mut bytes) = (0usize, 0usize);
        // Call ids with a result taken since the last call with that id: the nearest earlier
        // call joins the first result after it ([`ConvHolder::snapshot`]).
        let mut results: HashSet<&str> = HashSet::new();
        let mut start = self.entries.len();
        for (i, e) in self.entries.iter().enumerate().rev() {
            let n = match e {
                FeedEntry::User { .. }
                | FeedEntry::Run { .. }
                | FeedEntry::Note { .. }
                | FeedEntry::Exchange { .. } => 1,
                FeedEntry::RunEnd { .. } => 0,
                FeedEntry::ToolResult { call_id, .. } => {
                    results.insert(call_id);
                    1
                }
                FeedEntry::Assistant {
                    text,
                    thinking,
                    thinking_redacted,
                    tool_calls,
                    error,
                    ..
                } => {
                    let own = !(text.is_empty() && error.is_none() && !tool_calls.is_empty());
                    let shown = shows_thinking(thinking.as_deref(), *thinking_redacted);
                    let calls: HashSet<&str> = tool_calls.iter().map(|c| c.id.as_str()).collect();
                    let joined = calls.iter().filter(|c| results.remove(*c)).count();
                    usize::from(shown) + usize::from(own) + calls.len() - joined
                }
            };
            let b = e.held_bytes();
            if !go(i, items + n, bytes + b) && start < self.entries.len() {
                break;
            }
            items += n;
            bytes += b;
            start = i;
        }
        start
    }

    /// The index of the oldest held entry the snapshot shows: the newest entries within
    /// [`MAX_SNAPSHOT_ITEMS`] items and [`MAX_SNAPSHOT_BYTES`] bytes (plus what "Show older
    /// messages" added), and always the newest one.
    fn shown_from(&self) -> usize {
        let max_items = MAX_SNAPSHOT_ITEMS.saturating_add(self.extra_items);
        let max_bytes = MAX_SNAPSHOT_BYTES.saturating_add(self.extra_bytes);
        self.walk_back(|_, items, bytes| items <= max_items && bytes <= max_bytes)
    }

    /// Grows the snapshot's budget so that it shows the held entries from index `from` on.
    fn show_from(&mut self, from: usize) {
        let (mut items, mut bytes) = (0, 0);
        self.walk_back(|i, it, by| {
            if i < from {
                return false;
            }
            (items, bytes) = (it, by);
            true
        });
        self.extra_items = self
            .extra_items
            .max(items.saturating_sub(MAX_SNAPSHOT_ITEMS));
        self.extra_bytes = self
            .extra_bytes
            .max(bytes.saturating_sub(MAX_SNAPSHOT_BYTES));
    }

    /// Shows up to [`EARLIER_PAGE`] more held entries that the snapshot leaves out. Returns
    /// `false` when it shows every held entry already (a page must come from the runtime).
    pub fn reveal_earlier(&mut self) -> bool {
        let start = self.shown_from();
        if start == 0 {
            return false;
        }
        self.show_from(start.saturating_sub(EARLIER_PAGE));
        self.rev += 1;
        true
    }

    /// Grows the snapshot to include held entry `id`. `None` when no held entry has that id,
    /// else whether the snapshot changed.
    pub fn reveal_entry(&mut self, id: &str) -> Option<bool> {
        if !self.ids.contains(id) {
            return None;
        }
        let at = self.entries.iter().position(|e| e.id() == id)?;
        if at >= self.shown_from() {
            return Some(false);
        }
        self.show_from(at);
        self.rev += 1;
        Some(true)
    }

    /// The oldest held entry's id.
    pub fn oldest(&self) -> Option<&str> {
        self.entries.first().map(FeedEntry::id)
    }

    #[cfg(test)]
    pub fn has_earlier(&self) -> bool {
        self.has_earlier
    }

    /// The newest held entry's id.
    pub fn newest(&self) -> Option<&str> {
        self.entries.last().map(FeedEntry::id)
    }

    /// Newer entries exist than the held ones.
    pub fn has_later(&self) -> bool {
        self.detached
    }

    /// Whether [`ConvHolder::prepend_page`] could add anything: earlier entries exist and an
    /// entry is held to page back from.
    pub fn can_load_earlier(&self) -> bool {
        self.has_earlier && !self.entries.is_empty()
    }

    /// Replaces the held entries with `entries` (duplicate ids dropped).
    fn replace(&mut self, entries: Vec<FeedEntry>, has_earlier: bool) {
        self.ids.clear();
        self.entries = entries
            .into_iter()
            .filter(|e| self.ids.insert(e.id().to_owned()))
            .collect();
        self.bytes = self.entries.iter().map(FeedEntry::held_bytes).sum();
        self.has_earlier = has_earlier;
        self.detached = false;
        self.extra_items = 0;
        self.extra_bytes = 0;
        self.drop_oldest();
        self.rev += 1;
    }

    /// Past [`MAX_HELD`] entries or [`MAX_HELD_BYTES`], drops the oldest entries until under
    /// both, and marks earlier ones.
    fn drop_oldest(&mut self) {
        let mut n = self.entries.len().saturating_sub(MAX_HELD);
        let mut bytes = self.bytes;
        for e in &self.entries[..n] {
            bytes -= e.held_bytes();
        }
        while bytes > MAX_HELD_BYTES && n < self.entries.len() {
            bytes -= self.entries[n].held_bytes();
            n += 1;
        }
        if n == 0 {
            return;
        }
        for e in self.entries.drain(..n) {
            self.ids.remove(e.id());
        }
        self.bytes = bytes;
        self.has_earlier = true;
    }

    /// The run failure shown under the transcript (`UiLive::failure`). For a scheduled run with
    /// no usable provider, or skipped for want of a network: [`IN_ROW`] when its row says it
    /// ([`ConvHolder::snapshot`]), and the row's words when there is no row, as for a model that
    /// is not listed.
    pub fn shown_failure(&self, failure: Option<String>) -> Option<String> {
        let failure = failure?;
        // The run is at the newest end, which a detached window does not hold.
        let newest = match (&self.tail, self.detached) {
            (Some((_, tail)), true) => tail.as_slice(),
            _ => &self.entries,
        };
        match (last_turn(newest), failure.split_once(": ")) {
            (Turn::Other, _) => Some(failure),
            (Turn::Skipped(_), Some(("model_error", _))) => Some(IN_ROW.to_owned()),
            (Turn::Skipped(_), Some(("no_model", _))) => Some(SKIPPED_ROW.to_owned()),
            (Turn::Scheduled, Some(("model_error", detail)))
                if detail.starts_with(NOT_CONFIGURED) =>
            {
                Some(IN_ROW.to_owned())
            }
            (Turn::Scheduled, Some(("no_model", NO_MODEL_CONFIGURED))) => {
                Some(NO_PROVIDER_ROW.to_owned())
            }
            (Turn::Scheduled, Some(("no_model", _))) => Some(MODEL_UNAVAILABLE_ROW.to_owned()),
            _ => Some(failure),
        }
    }

    /// The items of the shown entries ([`ConvHolder::shown_from`]): one per user and
    /// assistant entry, each tool call a [`UiItemKind::Tool`] item right after its assistant
    /// entry, completed by the first later result with the same call id that no nearer call
    /// took. Call ids can repeat across turns (pi-ai's openai-completions writes
    /// `toolCall.id || ""`), so a tool item is keyed `tool:<assistant entry id>:<call id>`, as
    /// pi-durable keys tool tasks per assistant entry (`harness/generation.js`
    /// `createToolTask`); a repeated id within one entry is one call, as upstream's
    /// `readCalls` takes the first. A result no shown call takes is a tool item without
    /// arguments, keyed by its own entry id. An assistant entry with no text, no error and only
    /// tool calls yields only its tool items. An assistant entry with reasoning, or with some
    /// redacted, yields a [`UiItemKind::Thinking`] item keyed `thinking:<entry id>` before its
    /// other items. Held entries left out count as earlier ones.
    pub fn snapshot(&self) -> UiConversation {
        let start = self.shown_from();
        let shown = &self.entries[start..];
        // Each result's call: the nearest earlier assistant entry with its id, if it is still
        // open (by index into `shown`).
        let mut open: HashMap<&str, usize> = HashMap::new();
        let mut results: HashMap<(usize, &str), &FeedEntry> = HashMap::new();
        let mut joined: HashSet<usize> = HashSet::new();
        for (i, e) in shown.iter().enumerate() {
            match e {
                FeedEntry::ToolResult { call_id, .. } => {
                    if let Some(a) = open.remove(call_id.as_str()) {
                        results.insert((a, call_id), e);
                        joined.insert(i);
                    }
                }
                FeedEntry::Assistant { tool_calls, .. } => {
                    for c in tool_calls {
                        open.insert(&c.id, i);
                    }
                }
                FeedEntry::User { .. }
                | FeedEntry::Run { .. }
                | FeedEntry::RunEnd { .. }
                | FeedEntry::Note { .. }
                | FeedEntry::Exchange { .. } => {}
            }
        }
        // How each run ended, from every held entry: a row can be placed after its run's end.
        let mut ends: HashMap<&str, UiRunOutcome> = HashMap::new();
        for e in &self.entries {
            if let FeedEntry::RunEnd {
                task_id, outcome, ..
            } = e
            {
                ends.entry(task_id).or_insert(*outcome);
            }
        }
        let mut items = Vec::with_capacity(shown.len());
        // The user-side turn being answered.
        let mut turn = last_turn(&self.entries[..start]);
        for (i, e) in shown.iter().enumerate() {
            match e {
                FeedEntry::User {
                    id,
                    text,
                    origin,
                    reminder,
                    skipped,
                    ext,
                    skill,
                    template,
                    at_ms,
                    ..
                } => {
                    if !reminder {
                        turn = Turn::of(origin.as_deref(), *skipped);
                    }
                    items.push(UiItem {
                        key: id.clone(),
                        kind: UiItemKind::User,
                        text: text.clone(),
                        error: None,
                        tool: None,
                        run: None,
                        exchange: None,
                        origin: origin.clone(),
                        ext: ext.clone(),
                        skill: skill.clone(),
                        template: template.clone(),
                        redacted: false,
                        at_ms: shown_time(*at_ms),
                        truncated_bytes: to_i64(e.truncated()),
                    });
                }
                FeedEntry::Assistant {
                    id,
                    text,
                    thinking,
                    thinking_redacted,
                    tool_calls,
                    error,
                    task,
                    at_ms,
                    ..
                } => {
                    if shows_thinking(thinking.as_deref(), *thinking_redacted) {
                        items.push(UiItem {
                            key: format!("thinking:{id}"),
                            kind: UiItemKind::Thinking,
                            text: thinking.clone().unwrap_or_default(),
                            error: None,
                            tool: None,
                            run: None,
                            exchange: None,
                            origin: None,
                            ext: None,
                            skill: None,
                            template: None,
                            redacted: *thinking_redacted,
                            at_ms: None,
                            truncated_bytes: 0,
                        });
                    }
                    // In a scheduled run's row, PiDroid's words for a skipped run's error and
                    // for pi-ai's about a provider without auth.
                    // The automatic retries of a skipped run add nothing to its first row.
                    let said = matches!(turn, Turn::Skipped(Some(_)));
                    let skipped = turn.answered(error.is_some(), task.as_deref());
                    let error = &error.as_ref().map(|message| match turn {
                        _ if skipped => SKIPPED_ROW.to_owned(),
                        Turn::Scheduled if message.starts_with(NOT_CONFIGURED) => {
                            NO_PROVIDER_ROW.to_owned()
                        }
                        _ => message.clone(),
                    });
                    let mut own = e.truncated();
                    let repeat = said && skipped && text.is_empty();
                    if !(repeat || text.is_empty() && error.is_none() && !tool_calls.is_empty()) {
                        items.push(UiItem {
                            key: id.clone(),
                            kind: UiItemKind::Assistant,
                            text: text.clone(),
                            error: error.clone(),
                            tool: None,
                            run: None,
                            exchange: None,
                            origin: None,
                            ext: None,
                            skill: None,
                            template: None,
                            redacted: false,
                            at_ms: shown_time(*at_ms),
                            truncated_bytes: to_i64(own),
                        });
                        own = 0;
                    }
                    let mut seen: HashSet<&str> = HashSet::new();
                    for c in tool_calls {
                        if !seen.insert(&c.id) {
                            continue;
                        }
                        let result = results.get(&(i, c.id.as_str())).copied();
                        let mut item = tool_item(id, &c.id, &c.name, json_text(&c.args), result);
                        // An assistant entry without an item of its own reports its cuts on
                        // its first tool item.
                        item.truncated_bytes = item
                            .truncated_bytes
                            .saturating_add(to_i64(own))
                            .saturating_add(to_i64(c.truncated_bytes));
                        own = 0;
                        items.push(item);
                    }
                }
                FeedEntry::ToolResult {
                    id, call_id, name, ..
                } => {
                    if !joined.contains(&i) {
                        items.push(tool_item(id, call_id, name, None, Some(e)));
                    }
                }
                FeedEntry::Run {
                    id,
                    task_id,
                    ext,
                    command,
                    args,
                    action,
                    ..
                } => {
                    // A row names a command or an action, never both.
                    let (command, action) = match (command, action) {
                        (Some(c), _) => (Some(c.clone()), None),
                        (None, a) => (None, a.clone()),
                    };
                    items.push(UiItem {
                        key: id.clone(),
                        kind: UiItemKind::Run,
                        text: String::new(),
                        error: None,
                        tool: None,
                        run: Some(UiRunRow {
                            task_id: task_id.clone(),
                            ext: ext.clone(),
                            args: if command.is_some() {
                                args.clone().unwrap_or_default()
                            } else {
                                String::new()
                            },
                            command,
                            action,
                            outcome: ends.get(task_id.as_str()).copied(),
                        }),
                        exchange: None,
                        origin: None,
                        ext: None,
                        skill: None,
                        template: None,
                        redacted: false,
                        at_ms: None,
                        truncated_bytes: to_i64(e.truncated()),
                    });
                }
                FeedEntry::Note { id, text, .. } => items.push(UiItem {
                    key: id.clone(),
                    kind: UiItemKind::Note,
                    text: text.clone(),
                    error: None,
                    tool: None,
                    run: None,
                    exchange: None,
                    origin: None,
                    ext: None,
                    skill: None,
                    template: None,
                    redacted: false,
                    at_ms: None,
                    truncated_bytes: to_i64(e.truncated()),
                }),
                FeedEntry::Exchange {
                    id,
                    asker,
                    question,
                    answer,
                    at_ms,
                    ..
                } => items.push(UiItem {
                    key: id.clone(),
                    kind: UiItemKind::Exchange,
                    text: String::new(),
                    error: None,
                    tool: None,
                    run: None,
                    exchange: Some(UiExchange {
                        asker: asker.clone(),
                        question: question.clone(),
                        answer: answer.as_ref().map(answer_from),
                    }),
                    origin: None,
                    ext: None,
                    skill: None,
                    template: None,
                    redacted: false,
                    at_ms: shown_time(*at_ms),
                    truncated_bytes: to_i64(e.truncated()),
                }),
                FeedEntry::RunEnd { .. } => {}
            }
        }
        UiConversation {
            rev: self.rev,
            items,
            has_earlier: start > 0 || self.has_earlier,
            can_load_earlier: start > 0 || self.can_load_earlier(),
            has_later: self.detached,
            // Set by the feed, which knows the conversation.
            conversation_id: String::new(),
        }
    }
}

fn answer_from(answer: &FeedAnswer) -> UiExchangeAnswer {
    UiExchangeAnswer {
        fields: answer
            .fields
            .iter()
            .map(|f| UiExchangeField {
                label: f.label.clone(),
                value: f.value.clone(),
            })
            .collect(),
        button: answer.button.clone(),
    }
}

/// The latest time a `DateTime` holds, in Unix milliseconds (ECMA-262 §21.4.1.1).
const MAX_TIME_MS: u64 = 8_640_000_000_000_000;

/// A runtime-reported time as the UI takes it: out of a date's range counts as absent.
fn shown_time(at_ms: Option<u64>) -> Option<i64> {
    at_ms.filter(|t| *t <= MAX_TIME_MS).map(to_i64)
}

/// A tool item for call `call_id` of entry `entry_id` (its assistant entry, or for a result
/// without a shown call the result's own), completed by `result` (a
/// [`FeedEntry::ToolResult`]) if any.
fn tool_item(
    entry_id: &str,
    call_id: &str,
    name: &str,
    args_json: Option<String>,
    result: Option<&FeedEntry>,
) -> UiItem {
    let result_id = match result {
        Some(FeedEntry::ToolResult { id, .. }) => Some(id.clone()),
        _ => None,
    };
    let (text, done, is_error, details_json, ext, ver, cut) = match result {
        Some(FeedEntry::ToolResult {
            text,
            details,
            is_error,
            ext,
            ver,
            truncated_bytes,
            ..
        }) => (
            text.clone(),
            true,
            *is_error,
            details.as_ref().and_then(json_text),
            ext.clone(),
            ver.clone(),
            *truncated_bytes,
        ),
        _ => (String::new(), false, false, None, None, None, 0),
    };
    UiItem {
        key: tool_key(entry_id, call_id),
        kind: UiItemKind::Tool,
        text,
        error: None,
        tool: Some(UiToolCall {
            call_id: call_id.to_owned(),
            name: name.to_owned(),
            args_json,
            done,
            result_id,
            is_error,
            details_json,
            ext,
            ver,
        }),
        run: None,
        exchange: None,
        origin: None,
        ext: None,
        skill: None,
        template: None,
        redacted: false,
        at_ms: None,
        truncated_bytes: to_i64(cut),
    }
}

/// Whether an assistant entry has a [`UiItemKind::Thinking`] item: it has reasoning to show,
/// or some was redacted.
fn shows_thinking(thinking: Option<&str>, redacted: bool) -> bool {
    redacted || thinking.is_some_and(|t| !t.is_empty())
}

/// A tool item's key, which is also its tool view's surface key: `tool:`, the entry id (decimal
/// digits), `:` and the call id.
fn tool_key(entry_id: &str, call_id: &str) -> String {
    format!("tool:{entry_id}:{call_id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const KIB: usize = 1024;

    #[test]
    fn times_reach_user_and_assistant_items() {
        let entries = |at: Value| {
            serde_json::from_value::<Vec<FeedEntry>>(json!([
                {"id": "1", "role": "user", "text": "hi", "atMs": at},
                {"id": "2", "role": "assistant", "text": "yo", "toolCalls": [], "atMs": 5},
            ]))
            .unwrap()
        };
        let times = |e| {
            let mut holder = ConvHolder::default();
            holder.replace(e, false);
            let items = holder.snapshot().items;
            items.iter().map(|i| i.at_ms).collect::<Vec<_>>()
        };
        assert_eq!(
            times(entries(json!(1700000000000u64))),
            [Some(1700000000000), Some(5)]
        );
        // Past what a date holds, or not a number: no time, rather than a refused push.
        assert_eq!(
            times(entries(json!(8_640_000_000_000_001u64))),
            [None, Some(5)]
        );
        assert_eq!(times(entries(json!("yesterday"))), [None, Some(5)]);
    }

    fn user(id: u32, text: &str) -> FeedEntry {
        FeedEntry::User {
            id: id.to_string(),
            text: text.into(),
            origin: None,
            reminder: false,
            skipped: false,
            ext: None,
            skill: None,
            template: None,
            at_ms: None,
            truncated_bytes: 0,
        }
    }

    fn answer(id: u32, text: &str) -> FeedEntry {
        FeedEntry::Assistant {
            id: id.to_string(),
            text: text.into(),
            thinking: None,
            thinking_redacted: false,
            tool_calls: vec![],
            error: None,
            task: None,
            at_ms: None,
            truncated_bytes: 0,
        }
    }

    fn call(id: u32, text: &str, call_id: &str) -> FeedEntry {
        FeedEntry::Assistant {
            id: id.to_string(),
            text: text.into(),
            thinking: None,
            thinking_redacted: false,
            tool_calls: vec![FeedToolCall {
                truncated_bytes: 0,
                id: call_id.into(),
                name: "write".into(),
                args: json!({"path": "/files/notes.md"}),
            }],
            error: None,
            task: None,
            at_ms: None,
            truncated_bytes: 0,
        }
    }

    fn result(id: u32, call_id: &str, text: &str) -> FeedEntry {
        FeedEntry::ToolResult {
            id: id.to_string(),
            call_id: call_id.into(),
            name: "write".into(),
            text: text.into(),
            details: Some(json!({"n": 2})),
            is_error: false,
            ext: None,
            ver: None,
            truncated_bytes: 0,
        }
    }

    fn exchange(id: u32, more: Value) -> FeedEntry {
        let mut entry =
            json!({"id": id.to_string(), "role": "exchange", "question": "Which?", "atMs": 7});
        entry
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(entry).unwrap()
    }

    #[test]
    fn a_question_and_its_answer_are_one_item() {
        let mut h = ConvHolder::default();
        let answer = json!({"fields": [{"label": "Shade", "value": "dark"}, {"value": "matt"}], "button": "Send"});
        h.replace(
            vec![
                user(1, "go"),
                exchange(
                    2,
                    json!({"asker": "Assistant (quiz extension)", "answer": answer}),
                ),
                exchange(3, json!({})),
            ],
            false,
        );
        let c = h.snapshot();
        assert_eq!(keys(&c), ["1", "2", "3"]);
        let field = |label: Option<&str>, value: &str| UiExchangeField {
            label: label.map(str::to_owned),
            value: value.into(),
        };
        let item = &c.items[1];
        assert_eq!((item.kind, item.at_ms), (UiItemKind::Exchange, Some(7)));
        assert_eq!(
            item.exchange,
            Some(UiExchange {
                asker: Some("Assistant (quiz extension)".into()),
                question: "Which?".into(),
                answer: Some(UiExchangeAnswer {
                    fields: vec![field(Some("Shade"), "dark"), field(None, "matt")],
                    button: Some("Send".into()),
                }),
            })
        );
        let dismissed = c.items[2].exchange.as_ref().unwrap();
        assert_eq!((&dismissed.asker, &dismissed.answer), (&None, &None));
    }

    /// The turn being answered is still the prompt before the question.
    #[test]
    fn an_answer_to_a_question_is_no_turn() {
        let mut prompt = user(1, "Scheduled: brief");
        if let FeedEntry::User { origin, .. } = &mut prompt {
            *origin = Some("scheduled".into());
        }
        let held = [prompt, exchange(2, json!({"answer": {"fields": []}}))];
        assert_eq!(last_turn(&held), Turn::Scheduled);
    }

    #[test]
    fn a_question_s_texts_are_held_and_capped() {
        let answer = json!({"fields": [{"label": "ab", "value": "cde"}], "button": "fg"});
        let e = exchange(12, json!({"asker": "hij", "answer": answer}));
        assert_eq!(e.held_bytes(), "12".len() + "Which?".len() + 10);

        let long = "x".repeat(MAX_UI_TEXT + 5);
        let answer = json!({"fields": [{"label": long, "value": long}], "button": long});
        let mut e = exchange(
            1,
            json!({"asker": "a\u{202e}b", "question": long, "answer": answer, "truncatedBytes": 1}),
        );
        e.cap();
        assert_eq!(e.truncated(), 21);
        let FeedEntry::Exchange {
            asker,
            question,
            answer: Some(answer),
            ..
        } = e
        else {
            panic!("an answered question")
        };
        assert_eq!(asker.as_deref(), Some("a\u{fffd}b"));
        let field = &answer.fields[0];
        for text in [
            &question,
            field.label.as_ref().unwrap(),
            &field.value,
            answer.button.as_ref().unwrap(),
        ] {
            assert_eq!(text.len(), MAX_UI_TEXT);
        }
    }

    fn ids(h: &ConvHolder) -> Vec<String> {
        h.entries.iter().map(|e| e.id().to_owned()).collect()
    }

    fn keys(c: &UiConversation) -> Vec<&str> {
        c.items.iter().map(|i| i.key.as_str()).collect()
    }

    #[test]
    fn merge_appends_only_new() {
        let mut h = ConvHolder::default();
        assert!(h.merge_window(None, vec![user(1, "a"), answer(2, "b")]));
        let rev = h.snapshot().rev;
        assert!(!h.merge_window(None, vec![user(1, "a"), answer(2, "b")]));
        assert_eq!(h.snapshot().rev, rev);
        // The window moved on: overlapping ids, then new ones.
        assert!(h.merge_window(
            Some("1".into()),
            vec![answer(2, "b"), user(3, "c"), answer(4, "d")]
        ));
        assert_eq!(ids(&h), ["1", "2", "3", "4"]);
        assert!(!h.snapshot().has_earlier);
        // A window right after the newest held entry continues it too.
        assert!(h.merge_window(Some("4".into()), vec![user(5, "e")]));
        assert_eq!(ids(&h), ["1", "2", "3", "4", "5"]);
        assert!(h.snapshot().rev > rev);
    }

    #[test]
    fn a_push_bounds_and_checks_its_stale_ids() {
        let push = |stale: Vec<String>| {
            UiPush::parse(
                &json!({"conversationId": "1", "before": null, "stale": stale,
                    "live": {"busy": false, "slots": []}})
                .to_string(),
            )
        };
        assert_eq!(push(vec!["2".into()]).unwrap().stale, ["2"]);
        let e = push(vec!["2".into(); MAX_PUSH_ENTRIES + 1]).unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
        let e = push(vec!["x".into()]).unwrap_err();
        assert!(e.starts_with("BadHandle:"), "{e}");
    }

    #[test]
    fn stale_entries_leave_the_held_ones() {
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![user(1, "a"), user(2, "waiting")]);
        let rev = h.snapshot().rev;
        assert!(h.remove(&["2".into()]));
        assert!(h.merge_window(None, vec![user(1, "a"), user(3, "ran")]));
        assert_eq!(ids(&h), ["1", "3"]);
        assert!(h.snapshot().rev > rev);
        assert!(!h.remove(&["2".into()]));
    }

    #[test]
    fn gap_replaces_held() {
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![user(1, "a"), answer(2, "b")]);
        assert!(h.merge_window(Some("7".into()), vec![user(8, "x"), answer(9, "y")]));
        assert_eq!(ids(&h), ["8", "9"]);
        assert!(h.snapshot().has_earlier);
    }

    #[test]
    fn held_cap_drops_oldest() {
        let mut h = ConvHolder::default();
        let all: Vec<FeedEntry> = (0..1_001).map(|i| user(i, "t")).collect();
        for (i, chunk) in all.chunks(100).enumerate() {
            let before = (i > 0).then(|| (i * 100 - 1).to_string());
            assert!(h.merge_window(before, chunk.to_vec()));
        }
        assert_eq!(h.entries.len(), MAX_HELD);
        assert_eq!(h.oldest(), Some("1"));
        assert_eq!(h.entries.last().unwrap().id(), "1000");
        let snap = h.snapshot();
        assert!(snap.has_earlier);
        assert_eq!(snap.items.len(), MAX_SNAPSHOT_ITEMS);
    }

    /// Paging back past [`MAX_HELD`] moves the window: the newest drop, and it no longer reaches
    /// the newest entry.
    #[test]
    fn paging_back_past_the_cap_drops_the_newest() {
        let mut h = ConvHolder::default();
        let window: Vec<FeedEntry> = (1000..1100).map(|i| user(i, "t")).collect();
        h.merge_window(Some("999".into()), window);
        for start in (0..1000).rev().step_by(100) {
            let from = start + 1 - 100;
            assert!(h.prepend_page(
                (from..=start).map(|i| user(i, "t")).collect::<Vec<_>>(),
                from > 0
            ));
        }
        assert_eq!(h.entries.len(), MAX_HELD);
        assert_eq!(h.oldest(), Some("0"));
        assert_eq!(h.newest(), Some("999"));
        let c = h.snapshot();
        assert!(c.has_later && !c.has_earlier && !c.can_load_earlier);
        // The page's entries are all shown.
        assert_eq!(c.items[0].key, "0");
    }

    /// A window that is away from the newest end records pushes and takes them when it gets back.
    #[test]
    fn a_detached_window_merges_pushes_when_it_reattaches() {
        let mut h = detached();
        let shown = ids(&h);
        // A push meanwhile is not appended.
        let tail: Vec<FeedEntry> = (1100..1102).map(|i| user(i, "new")).collect();
        assert!(!h.merge_window(Some("1099".into()), tail));
        assert_eq!(ids(&h), shown);
        // A page towards the newest end, with more beyond it.
        let next: u32 = h.newest().unwrap().parse::<u32>().unwrap() + 1;
        assert!(h.append_page(
            (next..next + 50).map(|i| user(i, "t")).collect::<Vec<_>>(),
            true
        ));
        assert_eq!(h.newest(), Some((next + 49).to_string().as_str()));
        assert_eq!(h.entries.len(), MAX_HELD);
        assert!(h.snapshot().has_later && h.snapshot().has_earlier);
        // The last page reattaches, and what was pushed meanwhile follows.
        let next = next + 50;
        assert!(h.append_page(
            (next..1100).map(|i| user(i, "t")).collect::<Vec<_>>(),
            false
        ));
        assert!(!h.snapshot().has_later);
        assert_eq!(h.newest(), Some("1101"));
        assert_eq!(h.entries.len(), MAX_HELD);
    }

    #[test]
    fn loading_later_keeps_what_was_shown() {
        let mut h = detached();
        let first = h.snapshot().items[0].key.clone();
        let next: u32 = h.newest().unwrap().parse::<u32>().unwrap() + 1;
        h.append_page(
            (next..next + 20).map(|i| user(i, "t")).collect::<Vec<_>>(),
            true,
        );
        // 20 of the oldest went: the oldest shown is the oldest held.
        let after = h.snapshot();
        assert_eq!(after.items[0].key, h.entries[0].id());
        assert_ne!(after.items[0].key, first);
        assert!(after.items.len() >= MAX_HELD);
    }

    #[test]
    fn show_latest_goes_to_the_pushed_window() {
        let mut h = detached();
        assert!(h.merge_window(Some("1099".into()), vec![user(1100, "new")]) == false);
        let rev = h.rev();
        assert!(h.show_latest());
        assert!(h.rev() > rev);
        assert_eq!(ids(&h), ["1100"]);
        assert!(!h.snapshot().has_later && h.snapshot().has_earlier);
        assert!(!h.show_latest());
    }

    /// The window around a match: that block alone, detached while newer entries exist.
    #[test]
    fn jump_replaces_the_block() {
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("999".into()),
            (1000..1100).map(|i| user(i, "t")).collect::<Vec<_>>(),
        );
        h.jump(
            (10..60).map(|i| user(i, "t")).collect::<Vec<_>>(),
            true,
            true,
            "30",
        );
        assert_eq!(h.oldest(), Some("10"));
        assert!(h.snapshot().has_later && h.snapshot().has_earlier);
        assert_eq!(h.reveal_entry("30"), Some(false));
        // Reaching the newest end reattaches.
        h.jump(
            (1050..1100).map(|i| user(i, "t")).collect::<Vec<_>>(),
            true,
            false,
            "1060",
        );
        assert!(!h.snapshot().has_later);
        assert_eq!(h.newest(), Some("1099"));
    }

    /// A block that reaches the end of the history but not the recorded window stays detached.
    #[test]
    fn a_block_that_misses_the_window_stays_detached() {
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("999".into()),
            (1000..1100).map(|i| user(i, "t")).collect::<Vec<_>>(),
        );
        h.jump((1..5).map(|i| user(i, "t")).collect(), false, false, "2");
        assert_eq!(h.newest(), Some("4"));
        assert!(h.snapshot().has_later);
        assert!(h.show_latest());
        assert_eq!(h.newest(), Some("1099"));
    }

    /// Past the byte budget the window keeps the match.
    #[test]
    fn jump_keeps_the_match_within_the_budget() {
        let big = "x".repeat(MAX_UI_TEXT);
        let mut h = ConvHolder::default();
        h.jump((1..101).map(|i| user(i, &big)).collect(), true, true, "90");
        assert!(h.bytes <= MAX_HELD_BYTES);
        assert!(h.ids.contains("90"));
        assert!(h.snapshot().items.iter().any(|i| i.key == "90"));
    }

    /// Entries 0 to 999, held after paging back from a window of 1000 to 1099.
    fn detached() -> ConvHolder {
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("999".into()),
            (1000..1100).map(|i| user(i, "t")).collect::<Vec<_>>(),
        );
        for from in (0..10).rev() {
            h.prepend_page(
                (from * 100..from * 100 + 100)
                    .map(|i| user(i, "t"))
                    .collect(),
                from > 0,
            );
        }
        h
    }

    /// Entries of `MAX_UI_TEXT` bytes each: past [`MAX_HELD_BYTES`] the oldest drop, and a
    /// page prepends only what fits.
    #[test]
    fn held_bytes_drop_oldest() {
        let big = "x".repeat(MAX_UI_TEXT);
        let per = user(0, &big).held_bytes();
        let fit = MAX_HELD_BYTES / per;
        assert!(fit < MAX_HELD, "the byte budget binds first");
        let mut h = ConvHolder::default();
        let total = fit as u32 + 20;
        let all: Vec<u32> = (1..=total).collect();
        for (i, chunk) in all.chunks(100).enumerate() {
            let before = (i > 0).then(|| (i * 100).to_string());
            let window: Vec<_> = chunk.iter().map(|&n| user(n, &big)).collect();
            assert!(h.merge_window(before, window));
        }
        assert_eq!(h.entries.len(), fit);
        assert!(h.bytes <= MAX_HELD_BYTES);
        assert_eq!(
            h.bytes,
            h.entries.iter().map(FeedEntry::held_bytes).sum::<usize>()
        );
        assert_eq!(h.entries.last().unwrap().id(), total.to_string());
        assert_eq!(
            h.oldest(),
            Some((total - fit as u32 + 1).to_string().as_str())
        );
        assert!(h.snapshot().has_earlier);
        // A page past the budget drops the newest instead, and every entry is reached.
        assert!(h.prepend_page(vec![user(1, &big)], true));
        assert_eq!(h.oldest(), Some("1"));
        assert_eq!(h.entries.len(), fit);
        assert!(h.bytes <= MAX_HELD_BYTES);
        assert!(h.snapshot().has_later && h.snapshot().can_load_earlier);
    }

    #[test]
    fn prepend_page_orders_older_first() {
        let mut h = ConvHolder::default();
        h.merge_window(Some("4".into()), vec![user(5, "c"), answer(6, "d")]);
        assert!(h.has_earlier());
        assert!(h.prepend_page(vec![user(3, "b"), answer(4, "bb")], true));
        assert_eq!(ids(&h), ["3", "4", "5", "6"]);
        assert!(h.has_earlier());
        assert!(h.prepend_page(vec![user(1, "a"), answer(2, "aa")], false));
        assert_eq!(ids(&h), ["1", "2", "3", "4", "5", "6"]);
        assert!(!h.has_earlier());
        assert_eq!(h.oldest(), Some("1"));
        // Held ids are not added twice.
        assert!(!h.prepend_page(vec![user(1, "a")], false));
    }

    /// A run's end marks its row, also when the two are on different pages, and makes no item.
    /// The first end of a task counts.
    #[test]
    fn a_run_end_marks_its_row() {
        let entries = |v: serde_json::Value| serde_json::from_value::<Vec<FeedEntry>>(v).unwrap();
        let outcomes = |c: &UiConversation| {
            c.items
                .iter()
                .filter_map(|i| i.run.as_ref())
                .map(|r| r.outcome)
                .collect::<Vec<_>>()
        };
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("1".into()),
            entries(json!([
                {"id": "2", "role": "run", "taskId": "8", "ext": "acme", "action": "go"},
                {"id": "3", "role": "runEnd", "taskId": "7", "outcome": "failed"},
                {"id": "4", "role": "runEnd", "taskId": "7", "outcome": "stopped"},
            ])),
        );
        let c = h.snapshot();
        assert_eq!(keys(&c), ["2"]);
        assert_eq!(outcomes(&c), [None]);
        h.prepend_page(
            entries(json!([
                {"id": "1", "role": "run", "taskId": "7", "ext": "acme", "command": "review"},
            ])),
            false,
        );
        assert_eq!(outcomes(&h.snapshot()), [Some(UiRunOutcome::Failed), None]);
    }

    /// Arguments the cap drops are counted on their own call's row, not on the reply's.
    #[test]
    fn dropped_arguments_are_counted_on_their_call() {
        let big = "a".repeat(MAX_UI_JSON);
        let v = json!({"entries": [{"id": "1", "role": "assistant", "text": "on it",
            "toolCalls": [{"id": "c1", "name": "read", "args": {}},
                          {"id": "c2", "name": "write", "args": {"text": big}},
                          {"id": "c3", "name": "write", "truncatedBytes": 7}]}], "more": false});
        let mut h = ConvHolder::default();
        h.merge_window(None, FeedPage::parse(&v).unwrap().entries);
        let cut: Vec<(String, i64)> = h
            .snapshot()
            .items
            .iter()
            .map(|i| (i.key.clone(), i.truncated_bytes))
            .collect();
        assert_eq!(cut[0], ("1".to_owned(), 0));
        assert_eq!(cut[1], ("tool:1:c1".to_owned(), 0));
        assert!(cut[2].1 > MAX_UI_JSON as i64, "{cut:?}");
        assert_eq!(cut[3], ("tool:1:c3".to_owned(), 7));
    }

    #[test]
    fn tool_call_joined_to_result() {
        let mut h = ConvHolder::default();
        h.merge_window(
            None,
            vec![
                user(1, "write it"),
                call(2, "", "toolu_1"),
                result(3, "toolu_1", "Wrote 2 bytes"),
                answer(4, "Done."),
            ],
        );
        let c = h.snapshot();
        assert_eq!(keys(&c), ["1", "tool:2:toolu_1", "4"]);
        let tool = &c.items[1];
        assert_eq!(tool.kind, UiItemKind::Tool);
        assert_eq!(tool.text, "Wrote 2 bytes");
        let t = tool.tool.as_ref().unwrap();
        assert_eq!(t.name, "write");
        assert_eq!(
            t.args_json.as_deref(),
            Some(r#"{"path":"/files/notes.md"}"#)
        );
        assert!(t.done && !t.is_error);
        // The result's own entry (a render_ui result's names its render).
        assert_eq!(t.result_id.as_deref(), Some("3"));
        assert_eq!(t.details_json.as_deref(), Some(r#"{"n":2}"#));
        // With text, the assistant entry keeps its own item; the call waits for its result.
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![call(1, "Let me write.", "toolu_9")]);
        let c = h.snapshot();
        assert_eq!(keys(&c), ["1", "tool:1:toolu_9"]);
        assert_eq!(c.items[0].kind, UiItemKind::Assistant);
        assert!(!c.items[1].tool.as_ref().unwrap().done);
        assert_eq!(c.items[1].tool.as_ref().unwrap().result_id, None);
    }

    /// Call ids repeat across turns (openai-completions writes `""` for a missing id): each
    /// call keeps its own row and result, and a second `render_ui` with a reused id shows.
    #[test]
    fn repeated_call_ids_keep_their_rows() {
        for id in ["toolu_1", ""] {
            let mut h = ConvHolder::default();
            h.merge_window(
                None,
                vec![
                    user(1, "a"),
                    call(2, "", id),
                    result(3, id, "first"),
                    user(4, "b"),
                    call(5, "", id),
                    result(6, id, "second"),
                ],
            );
            let c = h.snapshot();
            assert_eq!(
                keys(&c),
                [
                    "1".to_string(),
                    format!("tool:2:{id}"),
                    "4".into(),
                    format!("tool:5:{id}")
                ]
            );
            assert_eq!(
                (c.items[1].text.as_str(), c.items[3].text.as_str()),
                ("first", "second")
            );
            // The newer call still running: its row waits, the older keeps its result.
            let mut h = ConvHolder::default();
            h.merge_window(
                None,
                vec![call(1, "", id), result(2, id, "first"), call(3, "", id)],
            );
            let c = h.snapshot();
            assert_eq!(keys(&c), [format!("tool:1:{id}"), format!("tool:3:{id}")]);
            assert!(c.items[0].tool.as_ref().unwrap().done);
            assert!(!c.items[1].tool.as_ref().unwrap().done);
        }
        // Two render_ui calls under one id: both rows, each with its own surfaces.
        let render = |id: u32, call_id: &str, surface: &str| FeedEntry::ToolResult {
            id: id.to_string(),
            call_id: call_id.into(),
            name: "render_ui".into(),
            text: "ok".into(),
            details: Some(json!({"surfaceIds": [surface]})),
            is_error: false,
            ext: None,
            ver: None,
            truncated_bytes: 0,
        };
        let mut h = ConvHolder::default();
        h.merge_window(
            None,
            vec![
                call(1, "", "c"),
                render(2, "c", "a"),
                call(3, "", "c"),
                render(4, "c", "b"),
            ],
        );
        let c = h.snapshot();
        let details: Vec<_> = c
            .items
            .iter()
            .map(|i| i.tool.as_ref().unwrap().details_json.clone().unwrap())
            .collect();
        assert_eq!(
            details,
            [r#"{"surfaceIds":["a"]}"#, r#"{"surfaceIds":["b"]}"#]
        );
        // The walk counts what the snapshot shows, two calls and two results under one id
        // included (the newer call joins the first result; the second is a row of its own).
        let mut h = ConvHolder::default();
        h.merge_window(
            None,
            vec![
                call(1, "", "c"),
                call(2, "", "c"),
                result(3, "c", "x"),
                result(4, "c", "y"),
            ],
        );
        let mut counted = 0;
        h.walk_back(|_, items, _| {
            counted = items;
            true
        });
        assert_eq!((counted, h.snapshot().items.len()), (3, 3));
        // A result whose call is not shown keys by its own entry.
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("1".into()),
            vec![result(2, "c", "x"), call(3, "", "c")],
        );
        assert_eq!(keys(&h.snapshot()), ["tool:2:c", "tool:3:c"]);
    }

    #[test]
    fn orphan_result_has_no_args() {
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("1".into()),
            vec![result(2, "toolu_1", "ok"), answer(3, "Done.")],
        );
        let c = h.snapshot();
        assert_eq!(keys(&c), ["tool:2:toolu_1", "3"]);
        let t = c.items[0].tool.as_ref().unwrap();
        assert_eq!(t.args_json, None);
        assert!(t.done);
        assert_eq!(c.items[0].text, "ok");
    }

    #[test]
    fn empty_window_keeps_held() {
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![user(1, "a"), answer(2, "b")]);
        let before = h.snapshot();
        assert!(!h.merge_window(Some("9".into()), vec![]));
        assert!(!h.merge_window(None, vec![]));
        assert_eq!(h.snapshot(), before);
        // Nothing held: an empty window still records whether earlier entries exist.
        let mut h = ConvHolder::default();
        assert!(!h.merge_window(None, vec![]));
        assert!(h.merge_window(Some("3".into()), vec![]));
        assert!(h.snapshot().has_earlier);
    }

    #[test]
    fn agent_stats_capped() {
        let push = json!({
            "conversationId": "1", "before": null,
            "live": {"busy": false, "slots": [], "agent": {
                "modelId": "claude-haiku-5-5", "modelName": format!("\u{202E}{}", "x".repeat(10 * KIB)),
                "thinkingLevel": "off", "contextTokens": -5, "contextWindow": 1e300, "images": false}},
        });
        let live = live_from(UiPush::parse(&push.to_string()).unwrap().live);
        let a = live.agent.unwrap();
        assert!(a.model_name.chars().count() <= 256);
        assert!(!a.model_name.contains('\u{202E}'));
        assert_eq!(a.context_tokens, None);
        assert_eq!(a.context_window, None);
        assert_eq!(a.images, Some(false));
        let bad = json!({"busy": false, "slots": [], "agent": {
            "modelId": "a b", "modelName": "n", "thinkingLevel": "off"}});
        let feed: FeedLive = serde_json::from_value(bad).unwrap();
        assert_eq!(live_from(feed).agent, None);
    }

    #[test]
    fn agent_folder_shown_only_when_allowed() {
        let folder = |f: Value| {
            let live = json!({"busy": false, "slots": [], "agent": {
                "modelId": "m", "modelName": "n", "thinkingLevel": "off", "folder": f}});
            let feed: FeedLive = serde_json::from_value(live).unwrap();
            live_from(feed).agent.unwrap().folder
        };
        assert_eq!(
            folder(json!("/files/repos/x/")).as_deref(),
            Some("/files/repos/x")
        );
        assert_eq!(folder(json!("/workspace")), None);
        assert_eq!(folder(json!("/inbox/x")), None);
        assert_eq!(folder(Value::Null), None);
    }

    #[test]
    fn caps_long_fields() {
        let output = "é".repeat(KIB * KIB); // 2 MiB
        let details = json!({"blob": "x".repeat(100 * KIB)});
        let details_len = details.to_string().len();
        let push = json!({
            "conversationId": "1",
            "before": null,
            "entries": [
                {"id": "1", "role": "assistant", "text": "", "toolCalls": [
                    {"id": "c1", "name": "read", "args": {"path": "/files/big"}},
                    {"id": "c2", "name": "read", "args": {"path": "/files/x"}},
                ]},
                {"id": "2", "role": "toolResult", "callId": "c1", "name": "read", "text": output, "isError": false},
                {"id": "3", "role": "toolResult", "callId": "c2", "name": "read", "text": "ok",
                 "details": details, "isError": false, "truncatedBytes": 5},
            ],
            "live": {"busy": true, "streaming": "y".repeat(300 * KIB), "thinking": "t".repeat(300 * KIB), "slots": [
                {"callId": "c3", "taskId": "42", "name": "read", "status": "running",
                 "output": output, "details": {"blob": "z".repeat(70 * KIB)}},
            ]},
        });
        let push = UiPush::parse(&push.to_string()).unwrap();
        let mut h = ConvHolder::default();
        h.merge_window(push.before, push.entries.unwrap().to_vec());
        let c = h.snapshot();
        let big = &c.items[0];
        assert_eq!(big.text.len(), MAX_UI_TEXT);
        assert_eq!(big.truncated_bytes, (2 * KIB * KIB - 256 * KIB) as i64);
        let small = &c.items[1];
        assert_eq!(small.tool.as_ref().unwrap().details_json, None);
        assert_eq!(small.truncated_bytes, (details_len + 5) as i64);

        let live = live_from(push.live);
        assert_eq!(live.streaming.unwrap().len(), MAX_UI_TEXT);
        assert_eq!(live.streaming_thinking.unwrap().len(), MAX_UI_TEXT);
        let slot = &live.slots[0];
        assert_eq!(slot.output.as_ref().unwrap().len(), MAX_UI_TEXT);
        assert_eq!(slot.details_json, None);
        assert!(slot.truncated_bytes > (2 * KIB * KIB - 256 * KIB) as i64);
        assert_eq!(slot.task_id.as_deref(), Some("42"));

        // A cut never splits a character.
        let mut s = format!("a{}", "😀".repeat(100 * KIB));
        let mut cut = 0;
        cap_text(&mut s, &mut cut);
        assert_eq!(s.len(), MAX_UI_TEXT - 3);
        assert_eq!(cut, (1 + 400 * KIB - (MAX_UI_TEXT - 3)) as u64);
    }

    #[test]
    fn a_scheduled_run_without_a_provider_says_so() {
        let scheduled = |id| {
            let mut e = user(id, "Scheduled: Check");
            if let FeedEntry::User { origin, .. } = &mut e {
                *origin = Some("scheduled".into());
            }
            e
        };
        let refused = |id, message: &str| {
            let mut e = answer(id, "");
            if let FeedEntry::Assistant { error, .. } = &mut e {
                *error = Some(message.into());
            }
            e
        };
        let pi = "Provider is not configured: a";
        let failure = format!("model_error: {pi}");
        let row = "No model provider is set up, so this didn't run. Add one in Settings.";

        // The row says it, so the line under the transcript does not repeat it.
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![scheduled(1), refused(2, pi)]);
        assert_eq!(h.snapshot().items[1].error.as_deref(), Some(row));
        // The failure stays, for Retry.
        let in_row = Some(IN_ROW.to_owned());
        assert_eq!(h.shown_failure(Some(failure.clone())), in_row);
        // A model that is gone leaves no row: the line says it.
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![scheduled(1)]);
        let gone = Some("no_model: Model a/b is not available".to_string());
        assert_eq!(
            h.shown_failure(gone).as_deref(),
            Some(MODEL_UNAVAILABLE_ROW)
        );
        let none = Some(format!("no_model: {NO_MODEL_CONFIGURED}"));
        assert_eq!(h.shown_failure(none).as_deref(), Some(row));
        let other = Some("model_error: 400".to_string());
        assert_eq!(h.shown_failure(other.clone()), other);
        // A reminder that fires is no turn: what failed before it is still what failed.
        let reminder = |id| {
            let mut e = scheduled(id);
            if let FeedEntry::User { reminder, .. } = &mut e {
                *reminder = true;
            }
            e
        };
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![user(1, "hi"), refused(2, pi), reminder(3)]);
        assert_eq!(h.snapshot().items[1].error.as_deref(), Some(pi));
        assert_eq!(
            h.shown_failure(Some(failure.clone())),
            Some(failure.clone())
        );
        let gone = Some("no_model: Model a/b is not available".to_string());
        assert_eq!(h.shown_failure(gone.clone()), gone);
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![scheduled(1), reminder(2), refused(3, pi)]);
        assert_eq!(h.snapshot().items[2].error.as_deref(), Some(row));
        // The user's own turn after it keeps the runtime's words.
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![scheduled(1), user(2, "hi"), refused(3, pi)]);
        assert_eq!(h.snapshot().items[2].error.as_deref(), Some(pi));
        assert_eq!(h.shown_failure(Some(failure.clone())), Some(failure));
    }

    #[test]
    fn a_run_skipped_offline_says_so_and_not_the_requests_error() {
        let skipped = |id| {
            let mut e = user(id, "Scheduled: Check");
            if let FeedEntry::User {
                origin, skipped, ..
            } = &mut e
            {
                *origin = Some("scheduled".into());
                *skipped = true;
            }
            e
        };
        let refused = |id| {
            let mut e = answer(id, "");
            if let FeedEntry::Assistant { error, .. } = &mut e {
                *error = Some("fetch failed".into());
            }
            e
        };
        let failure = Some("model_error: fetch failed".to_string());
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![skipped(1), refused(2)]);
        assert_eq!(h.snapshot().items[1].error.as_deref(), Some(SKIPPED_ROW));
        assert_eq!(h.shown_failure(failure.clone()).as_deref(), Some(IN_ROW));
        // No row for a model that was never listed: the line says it.
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![skipped(1)]);
        let gone = Some("no_model: Model a/b is not available".to_string());
        assert_eq!(h.shown_failure(gone).as_deref(), Some(SKIPPED_ROW));
        let by = |id, task: &str| {
            let mut e = refused(id);
            if let FeedEntry::Assistant { task: t, .. } = &mut e {
                *t = Some(task.into());
            }
            e
        };
        // The request's automatic retries are the same run; a Retry that fails says why.
        let mut h = ConvHolder::default();
        h.merge_window(
            None,
            vec![skipped(1), by(2, "7"), by(3, "7"), by(4, "7"), by(5, "7")],
        );
        // One row says it, however many times the request was tried.
        let items = h.snapshot().items;
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].error.as_deref(), Some(SKIPPED_ROW));
        assert_eq!(h.shown_failure(failure.clone()).as_deref(), Some(IN_ROW));
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![skipped(1), by(2, "7"), by(3, "7"), by(4, "9")]);
        let items = h.snapshot().items;
        assert_eq!(items.len(), 3);
        assert_eq!(items[1].error.as_deref(), Some(SKIPPED_ROW));
        assert_eq!(items[2].error.as_deref(), Some("fetch failed"));
        assert_eq!(h.shown_failure(failure.clone()), failure);
        // A run that got through is not skipped, whatever fails later.
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![skipped(1), answer(2, "done"), by(3, "7")]);
        assert_eq!(h.snapshot().items[2].error.as_deref(), Some("fetch failed"));
        assert_eq!(h.shown_failure(failure.clone()), failure);
    }

    #[test]
    fn cap_keeps_every_waiting_name() {
        let mut live: FeedLive = serde_json::from_value(json!({
            "busy": true,
            "slots": [],
            "waiting": [{
                "id": "1",
                "state": "waiting",
                "text": "t",
                "attachments": (0..20).map(|i| format!("f{i}")).collect::<Vec<_>>(),
            }],
        }))
        .unwrap();
        live.cap();
        assert_eq!(live.waiting[0].attachments.len(), 20);
    }

    #[test]
    fn cap_keeps_scheduled_origin() {
        let mut entry = |origin: &str| {
            let mut e = user(1, "Scheduled: x");
            if let FeedEntry::User { origin: o, .. } = &mut e {
                *o = Some(origin.into());
            }
            e.cap();
            e
        };
        let origin = |e: FeedEntry| match e {
            FeedEntry::User { origin, .. } => origin,
            _ => unreachable!(),
        };
        assert_eq!(origin(entry("scheduled")).as_deref(), Some("scheduled"));
        assert_eq!(origin(entry("action")).as_deref(), Some("action"));
        assert_eq!(origin(entry("extension")).as_deref(), Some("extension"));
        assert_eq!(origin(entry("other")), None);
    }

    #[test]
    fn parse_is_strict() {
        let ok =
            json!({"conversationId": "1", "before": "3", "live": {"busy": false, "slots": []}});
        let p = UiPush::parse(&ok.to_string()).unwrap();
        assert_eq!(p.before.as_deref(), Some("3"));
        assert!(p.entries.is_none());
        for bad in [
            json!({"conversationId": "1", "before": null, "live": {"busy": false, "slots": []}, "extra": 1}),
            json!({"conversationId": "1", "before": null, "live": {"busy": false, "slots": [], "x": 1}}),
            json!({"conversationId": "1", "before": null, "entries": [{"id": "1", "role": "system", "text": ""}], "live": {"busy": false, "slots": []}}),
            json!({"conversationId": "1", "before": null, "entries": [{"id": "1", "role": "user", "text": "", "x": 1}], "live": {"busy": false, "slots": []}}),
            json!([null, null, {"busy": false, "slots": []}]),
            json!({"before": null, "live": {"busy": false, "slots": []}}),
            json!({"conversationId": "c1", "before": null, "live": {"busy": false, "slots": []}}),
            json!({"conversationId": "", "before": null, "live": {"busy": false, "slots": []}}),
        ] {
            let e = UiPush::parse(&bad.to_string()).unwrap_err();
            assert!(e.starts_with("BadHandle:"), "{e}");
        }
        let many: Vec<Value> = (0..=MAX_PUSH_ENTRIES)
            .map(|i| json!({"id": i.to_string(), "role": "user", "text": "t"}))
            .collect();
        let e = UiPush::parse(
            &json!({"conversationId": "1", "before": null, "entries": many, "live": {"busy": false, "slots": []}})
                .to_string(),
        )
        .unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
    }

    fn live_json() -> Value {
        json!({"busy": false, "slots": []})
    }

    #[test]
    fn slot_carries_stamp() {
        let push = UiPush::parse(
            &json!({"conversationId": "1", "before": null, "entries": [
                {"role": "assistant", "id": "1", "text": "", "toolCalls": [{"id": "c1", "name": "write"}]},
                {"role": "toolResult", "id": "2", "callId": "c1", "name": "write", "text": "ok",
                 "isError": false, "ext": "fs-tools", "ver": "1.0.0"},
            ], "live": {"busy": true, "slots": [
                {"callId": "c2", "name": "write", "status": "running", "ext": "fs-tools", "ver": "1.0.0"},
                {"callId": "c3", "name": "debug", "status": "running"},
            ]}})
            .to_string(),
        )
        .unwrap();
        let live = live_from(push.live);
        assert_eq!(
            (live.slots[0].ext.as_deref(), live.slots[0].ver.as_deref()),
            (Some("fs-tools"), Some("1.0.0"))
        );
        assert_eq!(
            (live.slots[1].ext.as_deref(), live.slots[1].ver.as_deref()),
            (None, None)
        );
        let mut h = ConvHolder::default();
        h.merge_window(None, push.entries.unwrap().to_vec());
        let t = h.snapshot().items[0].tool.clone().unwrap();
        assert_eq!(
            (t.ext.as_deref(), t.ver.as_deref()),
            (Some("fs-tools"), Some("1.0.0"))
        );
    }

    #[test]
    fn bounds_slots_calls_and_ids() {
        let slots: Vec<Value> = (0..=MAX_SLOTS)
            .map(|i| json!({"callId": format!("c{i}"), "name": "read", "status": "running"}))
            .collect();
        let e = UiPush::parse(
            &json!({"conversationId": "1", "before": null, "live": {"busy": true, "slots": slots}})
                .to_string(),
        )
        .unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
        let calls: Vec<Value> = (0..=MAX_TOOL_CALLS)
            .map(|i| json!({"id": format!("c{i}"), "name": "read"}))
            .collect();
        let entry = json!({"id": "1", "role": "assistant", "text": "", "toolCalls": calls});
        let e = UiPush::parse(
            &json!({"conversationId": "1", "before": null, "entries": [entry], "live": live_json()}).to_string(),
        )
        .unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
        let e = FeedPage::parse(&json!({"entries": [entry], "more": false})).unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");

        let long = "n".repeat(1000);
        let push = json!({
            "conversationId": "1",
            "before": null,
            "entries": [{"id": "1", "role": "assistant", "text": "", "toolCalls": [{"id": long, "name": long}]}],
            "live": {"busy": true, "slots": [{"callId": long, "taskId": long, "name": long, "status": long}]},
        });
        let p = UiPush::parse(&push.to_string()).unwrap();
        match &p.entries.as_ref().unwrap()[0] {
            FeedEntry::Assistant {
                tool_calls,
                truncated_bytes,
                ..
            } => {
                assert_eq!(
                    (tool_calls[0].id.len(), tool_calls[0].name.len()),
                    (MAX_UI_ID, MAX_UI_ID)
                );
                assert_eq!(*truncated_bytes, 0);
                assert_eq!(tool_calls[0].truncated_bytes, 2 * (1000 - MAX_UI_ID) as u64);
            }
            e => panic!("{e:?}"),
        }
        let slot = &p.live.slots[0];
        assert_eq!(slot.call_id.len(), MAX_UI_ID);
        assert_eq!(slot.task_id.as_ref().unwrap().len(), MAX_UI_ID);
        assert_eq!(slot.name.len(), MAX_UI_ID);
        assert_eq!(slot.status.len(), MAX_UI_ID);
        assert_eq!(slot.truncated_bytes, 4 * (1000 - MAX_UI_ID) as u64);
    }

    /// Plan 2c Task 8: a slot's nested task ids reach the UI, each cut like an id, and more
    /// than [`MAX_NESTED_TASKS`] of them is refused.
    #[test]
    fn nested_task_ids_carried_and_bounded() {
        let long = "1".repeat(1000);
        let slot = json!({"callId": "c", "taskId": "10", "nestedTaskIds": ["11", long], "name": "codemode", "status": "running"});
        let push =
            json!({"conversationId": "1", "before": null, "live": {"busy": true, "slots": [slot]}});
        let p = UiPush::parse(&push.to_string()).unwrap();
        let s = &p.live.slots[0];
        assert_eq!(s.nested_task_ids[0], "11");
        assert_eq!(s.nested_task_ids[1].len(), MAX_UI_ID);
        assert_eq!(s.truncated_bytes, (1000 - MAX_UI_ID) as u64);
        let live = live_from(p.live);
        assert_eq!(live.slots[0].nested_task_ids[0], "11");
        // Absent: none.
        let bare = json!({"conversationId": "1", "before": null, "live": {"busy": true, "slots": [{"callId": "c", "name": "read", "status": "running"}]}});
        assert!(UiPush::parse(&bare.to_string()).unwrap().live.slots[0]
            .nested_task_ids
            .is_empty());
        let many: Vec<String> = (0..=MAX_NESTED_TASKS).map(|i| i.to_string()).collect();
        let slot =
            json!({"callId": "c", "nestedTaskIds": many, "name": "codemode", "status": "running"});
        let e = UiPush::parse(
            &json!({"conversationId": "1", "before": null, "live": {"busy": true, "slots": [slot]}})
                .to_string(),
        )
        .unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
    }

    /// Plan 2d Task 4: a composer turn that invoked a skill shows its name (cleaned, at most
    /// 64 characters) and the typed text; other items have none.
    #[test]
    fn user_item_carries_skill() {
        let long = "n".repeat(70);
        let push = json!({
            "conversationId": "1",
            "before": null,
            "entries": [
                {"id": "1", "role": "user", "text": "go", "skill": "notes"},
                {"id": "2", "role": "user", "text": "", "skill": format!("a\u{202e}b\n{long}")},
                {"id": "3", "role": "user", "text": "plain"},
            ],
            "live": {"busy": false, "slots": []},
        });
        let p = UiPush::parse(&push.to_string()).unwrap();
        let mut h = ConvHolder::default();
        h.merge_window(None, p.entries.unwrap().to_vec());
        let items = h.snapshot().items;
        assert_eq!(items[0].skill.as_deref(), Some("notes"));
        assert_eq!(items[0].text, "go");
        let odd = items[1].skill.clone().unwrap();
        assert_eq!(odd.chars().count(), 64);
        assert!(odd.starts_with("a\u{FFFD}b "), "{odd:?}");
        assert_eq!(items[2].skill, None);
    }

    /// Plan 2f Task 2: a turn made from a prompt template shows its name (cleaned, at most 64
    /// characters), with or without a skill; other items have none.
    #[test]
    fn user_item_carries_template() {
        let long = "n".repeat(70);
        let push = json!({
            "conversationId": "1",
            "before": null,
            "entries": [
                {"id": "1", "role": "user", "text": "Do it", "template": "t"},
                {"id": "2", "role": "user", "text": "Do it", "skill": "notes", "template": format!("a\u{202e}b\n{long}")},
                {"id": "3", "role": "user", "text": "plain"},
            ],
            "live": {"busy": false, "slots": []},
        });
        let p = UiPush::parse(&push.to_string()).unwrap();
        let mut h = ConvHolder::default();
        h.merge_window(None, p.entries.unwrap().to_vec());
        let items = h.snapshot().items;
        assert_eq!(items[0].template.as_deref(), Some("t"));
        assert_eq!(items[0].skill, None);
        assert_eq!(items[1].skill.as_deref(), Some("notes"));
        let odd = items[1].template.clone().unwrap();
        assert_eq!(odd.chars().count(), 64);
        assert!(odd.starts_with("a\u{FFFD}b "), "{odd:?}");
        assert_eq!(items[2].template, None);
    }

    #[test]
    fn runtime_truncated_bytes_clamped() {
        let push = json!({
            "conversationId": "1",
            "before": null,
            "entries": [{"id": "1", "role": "user", "text": "x".repeat(MAX_UI_TEXT + 10), "truncatedBytes": u64::MAX}],
            "live": {"busy": false, "slots": [{"callId": "c", "name": "n", "status": "s",
                "output": "y".repeat(MAX_UI_TEXT + 1), "truncatedBytes": u64::MAX}]},
        });
        let p = UiPush::parse(&push.to_string()).unwrap();
        assert_eq!(
            p.entries.as_ref().unwrap()[0].truncated(),
            MAX_SAFE_INTEGER + 10
        );
        assert_eq!(p.live.slots[0].truncated_bytes, MAX_SAFE_INTEGER + 1);
        // The cut itself never overflows.
        let mut cut = u64::MAX;
        let mut s = "z".repeat(MAX_UI_TEXT + 5);
        cap_text(&mut s, &mut cut);
        assert_eq!(cut, u64::MAX);
    }

    #[test]
    fn entry_ids_are_decimal() {
        for bad in [
            "",
            "x1",
            "1.5",
            "-1",
            "01a",
            " 1",
            "12345678901234567",
            "9007199254740992",
        ] {
            let push = json!({"conversationId": "1", "before": null, "entries": [{"id": bad, "role": "user", "text": "t"}], "live": live_json()});
            let e = UiPush::parse(&push.to_string()).unwrap_err();
            assert!(e.starts_with("BadHandle:"), "{bad:?}: {e}");
            assert!(!valid_entry_id(bad), "{bad:?}");
        }
        assert!(valid_entry_id("0") && valid_entry_id("9007199254740991"));
        for bad in ["0", "00", "01", "", "-1", "1.0", "c1", "9007199254740992"] {
            assert!(!valid_conversation_id(bad), "{bad:?}");
        }
        assert!(valid_conversation_id("1") && valid_conversation_id("9007199254740991"));
        // `before` names an entry too.
        let push =
            json!({"conversationId": "1", "before": "x".repeat(10_000), "live": live_json()});
        let e = UiPush::parse(&push.to_string()).unwrap_err();
        assert!(e.starts_with("BadHandle:"), "{e}");
        let e = FeedPage::parse(
            &json!({"entries": [{"id": "a", "role": "user", "text": "t"}], "more": false}),
        )
        .unwrap_err();
        assert!(e.starts_with("BadHandle:"), "{e}");
    }

    #[test]
    fn can_load_earlier() {
        let mut h = ConvHolder::default();
        // Nothing held but earlier entries exist: nothing to page back from.
        h.merge_window(Some("3".into()), vec![]);
        let c = h.snapshot();
        assert!(c.has_earlier && !c.can_load_earlier);
        h.merge_window(Some("3".into()), vec![user(4, "a")]);
        assert!(h.snapshot().can_load_earlier);
        h.prepend_page(vec![user(2, "b")], false);
        assert!(!h.snapshot().can_load_earlier);
    }

    /// Many small entries: the snapshot carries only the newest [`MAX_SNAPSHOT_ITEMS`] items;
    /// "Show older messages" shows the held ones a page at a time, and a page from the runtime once
    /// every held entry shows.
    #[test]
    fn snapshot_bounded_by_items() {
        let mut h = ConvHolder::default();
        // 150 rounds of a user entry, a call and its result: 450 entries, 450 items.
        let mut all = Vec::new();
        for r in 0..150u32 {
            let call_id = format!("c{r}");
            all.push(user(3 * r + 1, "go"));
            all.push(call(3 * r + 2, "", &call_id));
            all.push(result(3 * r + 3, &call_id, "ok"));
        }
        for (i, chunk) in all.chunks(150).enumerate() {
            let before = (i > 0).then(|| (i * 150).to_string());
            assert!(h.merge_window(before, chunk.to_vec()));
        }
        assert_eq!(h.entries.len(), 450);
        let c = h.snapshot();
        // Two items a round (the result joins its call): the newest 100 rounds.
        assert_eq!(c.items.len(), MAX_SNAPSHOT_ITEMS);
        assert_eq!(c.items[0].key, "151");
        assert_eq!(c.items.last().unwrap().key, "tool:449:c149");
        assert!(c.has_earlier && c.can_load_earlier);
        let rev = c.rev;
        assert!(h.reveal_earlier());
        let more = h.snapshot();
        assert!(more.rev > rev);
        assert!(more.items.len() > c.items.len());
        assert!(more.items.len() <= c.items.len() + EARLIER_PAGE);
        // The shown entries continue right before the earlier oldest: no gap.
        let old_first = c.items[0].key.clone();
        assert!(more.items.iter().any(|i| i.key == old_first));
        // A new entry does not grow the shown window past its budget.
        let newest = h.entries.last().unwrap().id().to_owned();
        assert!(h.merge_window(Some(newest), vec![user(451, "more")]));
        assert!(h.snapshot().items.len() <= more.items.len() + 1);
        while h.reveal_earlier() {}
        let all_shown = h.snapshot();
        assert_eq!(all_shown.items.len(), 451 - 150, "one tool item per call");
        assert!(!all_shown.has_earlier && !all_shown.can_load_earlier);
        // A replaced window starts from the default budget again.
        let big: Vec<FeedEntry> = (1000..1200).map(|i| user(i, "x")).collect();
        h.merge_window(Some("900".into()), big);
        let window: Vec<FeedEntry> = (1200..1300).map(|i| user(i, "x")).collect();
        h.merge_window(Some("1199".into()), window);
        assert_eq!(h.snapshot().items.len(), MAX_SNAPSHOT_ITEMS);
    }

    /// Big entries: the snapshot carries at most [`MAX_SNAPSHOT_BYTES`] of them (always the
    /// newest one), while more stay held.
    #[test]
    fn snapshot_bounded_by_bytes() {
        let big = "x".repeat(MAX_UI_TEXT);
        let per = user(0, &big).held_bytes();
        let mut h = ConvHolder::default();
        h.merge_window(None, (1..=50).map(|n| user(n, &big)).collect::<Vec<_>>());
        assert_eq!(h.entries.len(), 50, "all held: {} bytes", 50 * per);
        let c = h.snapshot();
        assert_eq!(c.items.len(), MAX_SNAPSHOT_BYTES / per);
        let shown: usize = c.items.iter().map(|i| i.key.len() + i.text.len()).sum();
        assert!(shown <= MAX_SNAPSHOT_BYTES);
        assert_eq!(c.items.last().unwrap().key, "50");
        assert!(!h.has_earlier() && c.has_earlier && c.can_load_earlier);
        assert!(h.reveal_earlier());
        assert_eq!(h.snapshot().items.len(), 50);
        assert!(!h.reveal_earlier());
        assert!(!h.snapshot().can_load_earlier);
        // One entry over the budget on its own still shows.
        let mut h = ConvHolder::default();
        let calls: Vec<FeedToolCall> = (0..MAX_TOOL_CALLS)
            .map(|i| FeedToolCall {
                truncated_bytes: 0,
                id: format!("c{i}"),
                name: "w".into(),
                args: json!({"a": "y".repeat(MAX_UI_JSON - 16)}),
            })
            .collect();
        let huge = FeedEntry::Assistant {
            id: "1".into(),
            text: big.clone(),
            thinking: None,
            thinking_redacted: false,
            tool_calls: calls,
            error: None,
            task: None,
            at_ms: None,
            truncated_bytes: 0,
        };
        assert!(huge.held_bytes() > MAX_SNAPSHOT_BYTES);
        h.merge_window(None, vec![huge]);
        assert_eq!(h.snapshot().items.len(), 1 + MAX_TOOL_CALLS);
    }

    fn row(id: &str, title: &str, updated: i64, pinned: bool) -> Value {
        json!({"id": id, "title": title, "createdMs": 1, "updatedMs": updated, "pinned": pinned})
    }

    #[test]
    fn conversations_sorted_and_cleaned() {
        let push = json!({"items": [
            row("1", "Root", 10, false),
            row("2", "Hi\u{202E}there\nnext", 30, false),
            row("3", "Pinned", 5, true),
            row("2", "duplicate", 99, false),
            row("4", "\u{200B}\r\n", 20, false),
            row("5", &"é".repeat(300), 1, false),
        ]});
        let list = parse_conversations(&push.to_string()).unwrap();
        let ids: Vec<&str> = list.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["3", "2", "4", "1", "5"]);
        assert_eq!(list[1].title, "Hitherenext");
        assert_eq!(list[2].title, DEFAULT_TITLE);
        assert_eq!(list[4].title.len(), MAX_TITLE_BYTES);
        assert!(list.iter().all(|r| !r.title.chars().any(card_unsafe)));
    }

    #[test]
    fn conversations_bounded_and_strict() {
        // However many rows there are, all are taken.
        let many: Vec<Value> = (1..=10_000)
            .map(|i| row(&i.to_string(), "t", 1, false))
            .collect();
        let list = parse_conversations(&json!({ "items": many }).to_string()).unwrap();
        assert_eq!(list.len(), 10_000);
        for bad in [
            json!({"items": [row("c1", "t", 1, false)]}),
            json!({"items": [row("1", "t", 1, false)], "x": 1}),
            json!({"items": [{"id": "1", "title": "t", "createdMs": 1, "updatedMs": 1, "pinned": false, "x": 1}]}),
            json!({"items": [{"id": "1", "title": "t"}]}),
        ] {
            let e = parse_conversations(&bad.to_string()).unwrap_err();
            assert!(e.starts_with("BadHandle:"), "{e}");
        }
    }
}
