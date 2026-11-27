//! The conversation feed (plan 1c Task 3): the runtime pushes its view of the root
//! conversation through host function `ui_conversation` (`runtime-js/src/ui-feed.ts`). Rust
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

/// `Number.MAX_SAFE_INTEGER`: the most a runtime-reported `truncatedBytes` counts for.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
use crate::ui::api::types::{UiConversation, UiItem, UiItemKind, UiLive, UiSlot, UiToolCall};

/// Longest text field, in UTF-8 bytes; longer text is cut at a character boundary.
pub const MAX_UI_TEXT: usize = 256 * 1024;
/// Longest serialized `args`/`details`; larger ones are dropped.
pub const MAX_UI_JSON: usize = 64 * 1024;
/// Most entries in one push or page; more is refused `LimitExceeded`.
pub const MAX_PUSH_ENTRIES: usize = 200;
/// Most entries the app holds; the oldest drop past it.
pub const MAX_HELD: usize = 1_000;
/// Most bytes the held entries may take, counted once per entry ([`FeedEntry::held_bytes`]):
/// the oldest drop past it.
pub const MAX_HELD_BYTES: usize = 64 * 1024 * 1024;
/// Entries one "Load earlier" asks for.
pub const EARLIER_PAGE: usize = 50;
/// Most live tool slots in one push; more is refused `LimitExceeded`.
pub const MAX_SLOTS: usize = 64;
/// Most tool calls in one assistant entry; more is refused `LimitExceeded`.
pub const MAX_TOOL_CALLS: usize = 128;
/// Longest call id, tool name, task id or status, in UTF-8 bytes; longer ones are cut.
pub const MAX_UI_ID: usize = 256;
/// Most digits of an entry id (a Durable entry id: a safe integer in decimal).
const MAX_ENTRY_ID_DIGITS: usize = 16;

/// A tool call of an assistant entry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedToolCall {
    pub id: String,
    pub name: String,
    /// `Null` when absent (the runtime dropped it over `MAX_UI_JSON`).
    #[serde(default)]
    pub args: Value,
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
        /// Bytes cut or dropped by the caps (the runtime's, then Rust's).
        #[serde(default, deserialize_with = "truncated")]
        truncated_bytes: u64,
    },
    Assistant {
        id: String,
        text: String,
        tool_calls: Vec<FeedToolCall>,
        #[serde(default)]
        error: Option<String>,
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
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub details: Option<Value>,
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
    #[serde(default)]
    pub retry_at: Option<f64>,
    #[serde(default)]
    pub failure: Option<String>,
    pub slots: Vec<FeedSlot>,
}

/// One parsed, capped `ui_conversation` call.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiPush {
    /// The newest message entry before the window; `None` when the window starts the
    /// conversation.
    pub before: Option<String>,
    /// The window's entries, oldest first; absent when unchanged since the last push. Shared,
    /// so a live-only push can carry the previous window on without copying it.
    #[serde(default, deserialize_with = "shared_entries")]
    pub entries: Option<Arc<Vec<FeedEntry>>>,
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
        if let Some(n) = v["live"]["slots"].as_array().map(Vec::len) {
            if n > MAX_SLOTS {
                return Err(format!(
                    "LimitExceeded: {n} slots; one push carries at most {MAX_SLOTS}"
                ));
            }
        }
        let mut push: Self = host_args::parse(&v).map_err(bad)?;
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
    /// What this entry counts against [`MAX_HELD_BYTES`]: its id, texts, tool-call ids, names
    /// and arguments, and result details (JSON as text).
    pub(crate) fn held_bytes(&self) -> usize {
        match self {
            Self::User { id, text, .. } => id.len() + text.len(),
            Self::Assistant {
                id,
                text,
                tool_calls,
                error,
                ..
            } => {
                id.len()
                    + text.len()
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
                ..
            } => {
                id.len()
                    + call_id.len()
                    + name.len()
                    + text.len()
                    + details.as_ref().map_or(0, json_len)
            }
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::User { id, .. } | Self::Assistant { id, .. } | Self::ToolResult { id, .. } => id,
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
            } => *truncated_bytes,
        }
    }

    /// Applies the caps to every field, adding the cut bytes to `truncated_bytes`. The id is
    /// checked instead ([`valid_entry_id`]).
    pub(crate) fn cap(&mut self) {
        match self {
            Self::User {
                text,
                truncated_bytes: cut,
                ..
            } => {
                cap_text(text, cut);
            }
            Self::Assistant {
                text,
                tool_calls,
                error,
                truncated_bytes: cut,
                ..
            } => {
                cap_text(text, cut);
                cap_opt_text(error, cut);
                for c in tool_calls {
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
                truncated_bytes: cut,
                ..
            } => {
                cap_id(call_id, cut);
                cap_id(name, cut);
                cap_text(text, cut);
                cap_opt_json(details, cut);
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
        cap_id(&mut self.name, cut);
        cap_id(&mut self.status, cut);
        cap_opt_text(&mut self.output, cut);
        cap_opt_json(&mut self.details, cut);
    }
}

impl FeedLive {
    fn cap(&mut self) {
        let mut cut = 0;
        cap_opt_text(&mut self.streaming, &mut cut);
        cap_opt_text(&mut self.failure, &mut cut);
        for s in &mut self.slots {
            s.cap();
        }
    }
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The live state as the UI shows it; caps applied.
pub(crate) fn live_from(mut feed: FeedLive) -> UiLive {
    feed.cap();
    UiLive {
        busy: feed.busy,
        streaming: feed.streaming,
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
                name: s.name,
                status: s.status,
                output: s.output,
                details_json: s.details.as_ref().and_then(json_text),
                truncated_bytes: to_i64(s.truncated_bytes),
            })
            .collect(),
    }
}

/// The entries the app holds (at most [`MAX_HELD`] taking at most [`MAX_HELD_BYTES`], oldest
/// first), whether older ones exist, and a revision that grows on every change. Outlives agent
/// restarts in the process.
#[derive(Debug, Default)]
pub(crate) struct ConvHolder {
    entries: Vec<FeedEntry>,
    ids: HashSet<String>,
    /// The held entries' [`FeedEntry::held_bytes`], summed.
    bytes: usize,
    /// The last page fit none of its entries in [`MAX_HELD_BYTES`]: no page can add more until
    /// the held entries are replaced.
    pages_full: bool,
    has_earlier: bool,
    rev: i64,
}

impl ConvHolder {
    /// Merges a pushed window (`before`: the newest message entry before it). Returns whether
    /// the items changed.
    ///
    /// An empty window changes nothing while entries are held (ruling R2). With nothing held,
    /// the window is taken. A window that continues what is held (it holds a held id, or
    /// `before` is the newest held id) appends its entries after the last held one; any other
    /// (a new runtime, a stall) replaces what is held.
    pub fn merge_window(&mut self, before: Option<String>, entries: Vec<FeedEntry>) -> bool {
        if entries.is_empty() && !self.entries.is_empty() {
            return false;
        }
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
    /// still exist. Past [`MAX_HELD`] or [`MAX_HELD_BYTES`] only the newest of the page that
    /// fit are kept. Returns whether entries were added.
    pub fn prepend_page(&mut self, entries: Vec<FeedEntry>, more: bool) -> bool {
        let mut seen = HashSet::new();
        let page: Vec<FeedEntry> = entries
            .into_iter()
            .filter(|e| !self.ids.contains(e.id()) && seen.insert(e.id().to_owned()))
            .collect();
        let room = MAX_HELD.saturating_sub(self.entries.len());
        let mut byte_room = MAX_HELD_BYTES.saturating_sub(self.bytes);
        // The newest of the page that fit both budgets.
        let fit = page
            .iter()
            .rev()
            .take(room)
            .take_while(|e| {
                let b = e.held_bytes();
                let fits = b <= byte_room;
                if fits {
                    byte_room -= b;
                }
                fits
            })
            .count();
        let skip = page.len() - fit;
        let has_earlier = more || skip > 0;
        let added = page.len() > skip;
        if !added {
            let full = skip > 0;
            if self.has_earlier != has_earlier || self.pages_full != full {
                self.has_earlier = has_earlier;
                self.pages_full = full;
                self.rev += 1;
            }
            return false;
        }
        let kept: Vec<FeedEntry> = page.into_iter().skip(skip).collect();
        self.ids.extend(kept.iter().map(|e| e.id().to_owned()));
        self.bytes += kept.iter().map(FeedEntry::held_bytes).sum::<usize>();
        self.entries.splice(0..0, kept);
        self.has_earlier = has_earlier;
        self.rev += 1;
        true
    }

    /// The oldest held entry's id.
    pub fn oldest(&self) -> Option<&str> {
        self.entries.first().map(FeedEntry::id)
    }

    #[cfg(test)]
    pub fn has_earlier(&self) -> bool {
        self.has_earlier
    }

    /// Whether [`ConvHolder::prepend_page`] could add anything: earlier entries exist, an
    /// entry is held to page back from, the held entries are under [`MAX_HELD`] and
    /// [`MAX_HELD_BYTES`], and the last page was not refused for want of bytes.
    pub fn can_load_earlier(&self) -> bool {
        self.has_earlier
            && !self.entries.is_empty()
            && self.entries.len() < MAX_HELD
            && self.bytes < MAX_HELD_BYTES
            && !self.pages_full
    }

    /// Replaces the held entries with `entries` (duplicate ids dropped).
    fn replace(&mut self, entries: Vec<FeedEntry>, has_earlier: bool) {
        self.ids.clear();
        self.entries = entries
            .into_iter()
            .filter(|e| self.ids.insert(e.id().to_owned()))
            .collect();
        self.bytes = self.entries.iter().map(FeedEntry::held_bytes).sum();
        self.pages_full = false;
        self.has_earlier = has_earlier;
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

    /// The items: one per user and assistant entry, each tool call a [`UiItemKind::Tool`] item
    /// right after its assistant entry, completed by the result with the same call id. A
    /// result whose call is not held is a tool item without arguments. An assistant entry with
    /// no text, no error and only tool calls yields only its tool items.
    pub fn snapshot(&self) -> UiConversation {
        let mut results: HashMap<&str, &FeedEntry> = HashMap::new();
        let mut calls: HashSet<&str> = HashSet::new();
        for e in &self.entries {
            match e {
                FeedEntry::ToolResult { call_id, .. } => {
                    results.entry(call_id).or_insert(e);
                }
                FeedEntry::Assistant { tool_calls, .. } => {
                    calls.extend(tool_calls.iter().map(|c| c.id.as_str()));
                }
                FeedEntry::User { .. } => {}
            }
        }
        let mut tool_keys: HashSet<&str> = HashSet::new();
        let mut items = Vec::with_capacity(self.entries.len());
        for e in &self.entries {
            match e {
                FeedEntry::User { id, text, .. } => items.push(UiItem {
                    key: id.clone(),
                    kind: UiItemKind::User,
                    text: text.clone(),
                    error: None,
                    tool: None,
                    truncated_bytes: to_i64(e.truncated()),
                }),
                FeedEntry::Assistant {
                    id,
                    text,
                    tool_calls,
                    error,
                    ..
                } => {
                    let mut own = e.truncated();
                    if !(text.is_empty() && error.is_none() && !tool_calls.is_empty()) {
                        items.push(UiItem {
                            key: id.clone(),
                            kind: UiItemKind::Assistant,
                            text: text.clone(),
                            error: error.clone(),
                            tool: None,
                            truncated_bytes: to_i64(own),
                        });
                        own = 0;
                    }
                    for c in tool_calls {
                        if !tool_keys.insert(&c.id) {
                            continue;
                        }
                        let result = results.get(c.id.as_str()).copied();
                        let mut item = tool_item(&c.id, &c.name, json_text(&c.args), result);
                        // An assistant entry without an item of its own reports its cuts on
                        // its first tool item.
                        item.truncated_bytes = item.truncated_bytes.saturating_add(to_i64(own));
                        own = 0;
                        items.push(item);
                    }
                }
                FeedEntry::ToolResult { call_id, name, .. } => {
                    if calls.contains(call_id.as_str()) || !tool_keys.insert(call_id) {
                        continue;
                    }
                    items.push(tool_item(call_id, name, None, Some(e)));
                }
            }
        }
        UiConversation {
            rev: self.rev,
            items,
            has_earlier: self.has_earlier,
            can_load_earlier: self.can_load_earlier(),
        }
    }
}

/// A tool item for call `call_id`, completed by `result` (a [`FeedEntry::ToolResult`]) if any.
fn tool_item(
    call_id: &str,
    name: &str,
    args_json: Option<String>,
    result: Option<&FeedEntry>,
) -> UiItem {
    let (text, done, is_error, details_json, cut) = match result {
        Some(FeedEntry::ToolResult {
            text,
            details,
            is_error,
            truncated_bytes,
            ..
        }) => (
            text.clone(),
            true,
            *is_error,
            details.as_ref().and_then(json_text),
            *truncated_bytes,
        ),
        _ => (String::new(), false, false, None, 0),
    };
    UiItem {
        key: format!("tool:{call_id}"),
        kind: UiItemKind::Tool,
        text,
        error: None,
        tool: Some(UiToolCall {
            call_id: call_id.to_owned(),
            name: name.to_owned(),
            args_json,
            done,
            is_error,
            details_json,
        }),
        truncated_bytes: to_i64(cut),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KIB: usize = 1024;

    fn user(id: u32, text: &str) -> FeedEntry {
        FeedEntry::User {
            id: id.to_string(),
            text: text.into(),
            truncated_bytes: 0,
        }
    }

    fn answer(id: u32, text: &str) -> FeedEntry {
        FeedEntry::Assistant {
            id: id.to_string(),
            text: text.into(),
            tool_calls: vec![],
            error: None,
            truncated_bytes: 0,
        }
    }

    fn call(id: u32, text: &str, call_id: &str) -> FeedEntry {
        FeedEntry::Assistant {
            id: id.to_string(),
            text: text.into(),
            tool_calls: vec![FeedToolCall {
                id: call_id.into(),
                name: "write".into(),
                args: json!({"path": "/files/notes.md"}),
            }],
            error: None,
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
            truncated_bytes: 0,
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
        assert_eq!(snap.items.len(), MAX_HELD);
        // A full page is refused once the cap is reached: nothing fits.
        assert!(!h.prepend_page(vec![user(0, "t")], false));
        assert!(h.has_earlier());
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
            let window = chunk.iter().map(|&n| user(n, &big)).collect();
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
        // No room for another big entry: a page adds nothing, and nothing more loads.
        assert!(!h.prepend_page(vec![user(1, &big)], true));
        assert!(h.has_earlier());
        assert!(!h.can_load_earlier());
        assert!(!h.snapshot().can_load_earlier);
        // Room for one small entry: only the page's newest that fits is kept.
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("10".into()),
            (11..11 + fit as u32 - 1).map(|n| user(n, &big)).collect(),
        );
        assert!(h.can_load_earlier());
        assert!(h.prepend_page(vec![user(8, &big), user(9, &big), user(10, &big)], false));
        assert_eq!(h.oldest(), Some("10"));
        assert!(h.bytes <= MAX_HELD_BYTES);
        assert!(h.has_earlier());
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
        assert_eq!(keys(&c), ["1", "tool:toolu_1", "4"]);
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
        assert_eq!(t.details_json.as_deref(), Some(r#"{"n":2}"#));
        // With text, the assistant entry keeps its own item; the call waits for its result.
        let mut h = ConvHolder::default();
        h.merge_window(None, vec![call(1, "Let me write.", "toolu_9")]);
        let c = h.snapshot();
        assert_eq!(keys(&c), ["1", "tool:toolu_9"]);
        assert_eq!(c.items[0].kind, UiItemKind::Assistant);
        assert!(!c.items[1].tool.as_ref().unwrap().done);
    }

    #[test]
    fn orphan_result_has_no_args() {
        let mut h = ConvHolder::default();
        h.merge_window(
            Some("1".into()),
            vec![result(2, "toolu_1", "ok"), answer(3, "Done.")],
        );
        let c = h.snapshot();
        assert_eq!(keys(&c), ["tool:toolu_1", "3"]);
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
    fn caps_long_fields() {
        let output = "é".repeat(KIB * KIB); // 2 MiB
        let details = json!({"blob": "x".repeat(100 * KIB)});
        let details_len = details.to_string().len();
        let push = json!({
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
            "live": {"busy": true, "streaming": "y".repeat(300 * KIB), "slots": [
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
    fn parse_is_strict() {
        let ok = json!({"before": "3", "live": {"busy": false, "slots": []}});
        let p = UiPush::parse(&ok.to_string()).unwrap();
        assert_eq!(p.before.as_deref(), Some("3"));
        assert!(p.entries.is_none());
        for bad in [
            json!({"before": null, "live": {"busy": false, "slots": []}, "extra": 1}),
            json!({"before": null, "live": {"busy": false, "slots": [], "x": 1}}),
            json!({"before": null, "entries": [{"id": "1", "role": "system", "text": ""}], "live": {"busy": false, "slots": []}}),
            json!({"before": null, "entries": [{"id": "1", "role": "user", "text": "", "x": 1}], "live": {"busy": false, "slots": []}}),
            json!([null, null, {"busy": false, "slots": []}]),
        ] {
            let e = UiPush::parse(&bad.to_string()).unwrap_err();
            assert!(e.starts_with("BadHandle:"), "{e}");
        }
        let many: Vec<Value> = (0..=MAX_PUSH_ENTRIES)
            .map(|i| json!({"id": i.to_string(), "role": "user", "text": "t"}))
            .collect();
        let e = UiPush::parse(
            &json!({"before": null, "entries": many, "live": {"busy": false, "slots": []}})
                .to_string(),
        )
        .unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
    }

    fn live_json() -> Value {
        json!({"busy": false, "slots": []})
    }

    #[test]
    fn bounds_slots_calls_and_ids() {
        let slots: Vec<Value> = (0..=MAX_SLOTS)
            .map(|i| json!({"callId": format!("c{i}"), "name": "read", "status": "running"}))
            .collect();
        let e = UiPush::parse(
            &json!({"before": null, "live": {"busy": true, "slots": slots}}).to_string(),
        )
        .unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
        let calls: Vec<Value> = (0..=MAX_TOOL_CALLS)
            .map(|i| json!({"id": format!("c{i}"), "name": "read"}))
            .collect();
        let entry = json!({"id": "1", "role": "assistant", "text": "", "toolCalls": calls});
        let e = UiPush::parse(
            &json!({"before": null, "entries": [entry], "live": live_json()}).to_string(),
        )
        .unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");
        let e = FeedPage::parse(&json!({"entries": [entry], "more": false})).unwrap_err();
        assert!(e.starts_with("LimitExceeded:"), "{e}");

        let long = "n".repeat(1000);
        let push = json!({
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
                assert_eq!(*truncated_bytes, 2 * (1000 - MAX_UI_ID) as u64);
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

    #[test]
    fn runtime_truncated_bytes_clamped() {
        let push = json!({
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
            let push = json!({"before": null, "entries": [{"id": bad, "role": "user", "text": "t"}], "live": live_json()});
            let e = UiPush::parse(&push.to_string()).unwrap_err();
            assert!(e.starts_with("BadHandle:"), "{bad:?}: {e}");
            assert!(!valid_entry_id(bad), "{bad:?}");
        }
        assert!(valid_entry_id("0") && valid_entry_id("9007199254740991"));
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
        // At the cap.
        let mut h = ConvHolder::default();
        let all: Vec<FeedEntry> = (0..1_001).map(|i| user(i, "t")).collect();
        for (i, chunk) in all.chunks(100).enumerate() {
            h.merge_window((i > 0).then(|| (i * 100 - 1).to_string()), chunk.to_vec());
        }
        let c = h.snapshot();
        assert!(c.has_earlier && !c.can_load_earlier);
    }
}
