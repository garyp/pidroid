//! The trusted approval channel's only entry from the UI: the user's answer to a pending
//! approval card. The runtime has no path here (spec §7.3).

use crate::broker::ApprovalAnswer;
use crate::ui::api::types::UiScope;
use crate::ui::api::{run, UiError};

/// Answers approval `id`: allow or deny, for `scope`. A second answer is `already_answered`,
/// which the UI treats as done.
pub async fn answer_approval(id: String, allow: bool, scope: UiScope) -> Result<(), UiError> {
    let answer = if allow {
        ApprovalAnswer::Allow(scope.into())
    } else {
        ApprovalAnswer::Deny(scope.into())
    };
    run(|app| async move { app.answer_approval(&id, answer).await }).await
}
