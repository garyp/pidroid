//! The trusted approval channel's only entry from the UI: the user's answer to a pending
//! approval card. The runtime has no path here (spec §7.3).

use crate::broker::ApprovalAnswer;
use crate::ui::api::types::UiScope;
use crate::ui::api::{run, UiError};

/// Answers approval `id`: allow or deny, for `scope`. With `allow`, `site` allows a page
/// request for its whole site ([`ApprovalAnswer::AllowSite`]; `invalid` on a card whose
/// `site_allowed` is false); a deny ignores it. A second answer is `already_answered`, which the
/// UI treats as done.
pub async fn answer_approval(
    id: String,
    allow: bool,
    scope: UiScope,
    site: bool,
) -> Result<(), UiError> {
    let answer = match (allow, site) {
        (true, true) => ApprovalAnswer::AllowSite(scope.into()),
        (true, false) => ApprovalAnswer::Allow(scope.into()),
        (false, _) => ApprovalAnswer::Deny(scope.into()),
    };
    run(|app| async move { app.answer_approval(&id, answer).await }).await
}
