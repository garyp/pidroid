//! The UI's value types.

use crate::surfaces::{StoredSurface, SurfaceInput};

/// A surface pinned to Home, in Home order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSurface {
    pub id: String,
    pub catalog_id: String,
    /// A JSON array of A2UI v1.0 components.
    pub components_json: String,
    /// A JSON object: the surface's data model.
    pub data_json: String,
}

/// A surface the user pins ([`crate::app::App::pin_surface`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSurfaceInput {
    pub catalog_id: String,
    pub components_json: String,
    pub data_json: String,
}

impl From<StoredSurface> for UiSurface {
    fn from(s: StoredSurface) -> Self {
        Self {
            id: s.id,
            catalog_id: s.catalog_id,
            components_json: s.components_json,
            data_json: s.data_json,
        }
    }
}

impl From<UiSurfaceInput> for SurfaceInput {
    fn from(s: UiSurfaceInput) -> Self {
        Self {
            catalog_id: s.catalog_id,
            components_json: s.components_json,
            data_json: s.data_json,
        }
    }
}

/// What a conversation item shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiItemKind {
    User,
    Assistant,
    Tool,
}

/// One tool call of a [`UiItemKind::Tool`] item, completed by its result once done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiToolCall {
    pub call_id: String,
    pub name: String,
    /// The call's arguments as JSON; `None` when not held (a result whose call is not loaded) or
    /// over `MAX_UI_JSON`.
    pub args_json: Option<String>,
    /// The call has a result.
    pub done: bool,
    pub is_error: bool,
    /// The result's `details` as JSON; `None` when absent or over `MAX_UI_JSON`.
    pub details_json: Option<String>,
}

/// One row of the conversation, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiItem {
    /// The entry id; `"tool:<callId>"` for a tool item.
    pub key: String,
    pub kind: UiItemKind,
    /// User text, assistant Markdown, or tool output.
    pub text: String,
    /// An assistant entry's error (`"stopped"` when aborted).
    pub error: Option<String>,
    /// Set for [`UiItemKind::Tool`].
    pub tool: Option<UiToolCall>,
    /// Bytes the caps cut or dropped from this item (`MAX_UI_TEXT`, `MAX_UI_JSON`).
    pub truncated_bytes: i64,
}

/// The conversation as the UI shows it: the held entries assembled into items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiConversation {
    /// Grows on every change.
    pub rev: i64,
    pub items: Vec<UiItem>,
    /// Older entries exist that are not held.
    pub has_earlier: bool,
    /// [`crate::app::App::load_earlier`] can add entries: `has_earlier`, an entry is held to
    /// page back from, and fewer than `MAX_HELD` are held. The UI shows "Load earlier" only
    /// while this is set.
    pub can_load_earlier: bool,
}

/// One tool call of the current round, live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiSlot {
    pub call_id: String,
    /// The call's tool task: a pending approval's `task_id` when the call waits on one.
    pub task_id: Option<String>,
    pub name: String,
    /// `pending`, `running`, `sleeping`, `waiting` or `done`.
    pub status: String,
    /// Running output.
    pub output: Option<String>,
    pub details_json: Option<String>,
    /// Bytes the caps cut or dropped from this slot.
    pub truncated_bytes: i64,
}

/// The conversation's live state. `streaming` and `failure` are cut to `MAX_UI_TEXT` like
/// every text field, but the bytes cut from them are not counted anywhere (only slots carry
/// `truncated_bytes`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiLive {
    /// A run is under way.
    pub busy: bool,
    /// The text of the answer being streamed.
    pub streaming: Option<String>,
    /// When the next model request is retried (epoch ms).
    pub retry_at_ms: Option<i64>,
    /// Why the newest run ended without an answer (`"<reason>: <detail>"`).
    pub failure: Option<String>,
    pub slots: Vec<UiSlot>,
}
