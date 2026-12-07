//! The core's API for the Flutter UI (plan 1c): [`api`] holds the types that cross to Dart;
//! [`app`] adds the UI's methods to [`crate::app::App`]; [`conversation`] is the conversation
//! feed the runtime pushes.

pub mod api;
frb_hidden! {
    mod app;
    pub(crate) mod attachments;
    pub mod conversation;
    pub mod export_md;
    mod inbox;
    pub(crate) mod providers;
    mod signin;
}

pub(crate) use app::ConvFeed;
#[cfg(target_os = "android")]
pub(crate) use inbox::{notification_answer, notification_json};
