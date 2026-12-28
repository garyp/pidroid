//! The core's API for the Flutter UI (plan 1c): [`api`] holds the types that cross to Dart;
//! [`app`] adds the UI's methods to [`crate::app::App`]; [`conversation`] is the conversation
//! feed the runtime pushes.

pub mod api;
pub(crate) mod review;
frb_hidden! {
    mod app;
    pub(crate) mod attachments;
    pub mod conversation;
    pub mod debug_info;
    pub(crate) mod drafts;
    pub mod export_bug;
    pub mod export_md;
    pub(crate) mod inbox;
    pub(crate) mod providers;
    mod signin;
}

pub(crate) use app::ConvFeed;

/// Test-only: the trusted card the UI gets for pending approval `p` (`UiInbox::approvals`).
#[cfg(feature = "test-hooks")]
pub fn debug_approval_view(p: &crate::broker::PendingApproval) -> api::types::UiApproval {
    inbox::approval_view(p)
}
#[cfg(target_os = "android")]
pub(crate) use inbox::{notification_answer, notification_json, question_notification_json};
