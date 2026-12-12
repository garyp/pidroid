//! The trusted approval channel's only entry from the UI: the user's answer to a pending
//! approval card. The runtime has no path here (spec §7.3).

use flutter_rust_bridge::frb;

use crate::broker::{ApprovalAnswer, GrantScope};
use crate::ui::api::types::{UiReach, UiScope};
use crate::ui::api::{run, UiError};

/// Answers approval `id`: allow or deny, for `scope`. With `allow`, `reach` says what it
/// covers: the request ([`UiReach::Page`]), its whole site ([`ApprovalAnswer::AllowSite`];
/// `invalid` on a card whose `site_allowed` is false) or the site's registrable domain and its
/// subdomains ([`ApprovalAnswer::AllowSubdomains`]; `invalid` on a card without a `domain`). A
/// deny ignores `reach`. A second answer is `already_answered`, which the UI treats as done.
/// The site and the site-and-subdomains buttons with Once answer for 1 hour, as the card's
/// `site_label` and `domain_label` say ([`answer_of`]).
pub async fn answer_approval(
    id: String,
    allow: bool,
    scope: UiScope,
    reach: UiReach,
) -> Result<(), UiError> {
    run(|app| async move {
        app.answer_approval(&id, answer_of(allow, scope, reach))
            .await
    })
    .await
}

/// Answers picker card `id` with the user's pick: allows the items `ids` (ids the card's
/// `choices` offer) for `scope`, each its own grant (`Once`: for this call only). `invalid` for
/// a card without a picker, no item, more than the card allows, or an id it does not offer (a
/// covered item included); a second answer is `already_answered`. A plain Allow on the card
/// takes its ticked items ([`answer_approval`]); Deny is [`answer_approval`] with `allow`
/// false.
pub async fn answer_picked_approval(
    id: String,
    scope: UiScope,
    ids: Vec<String>,
) -> Result<(), UiError> {
    run(|app| async move { app.answer_picked_approval(&id, scope.into(), ids).await }).await
}

/// The broker's answer for a card's button. The site and site-and-subdomains buttons never
/// answer Once (W3 C4): with Once selected they answer for 1 hour, which the card states with
/// its `site_label` and `domain_label` ([`crate::broker::SITE_FOR_HOUR`],
/// [`crate::broker::DOMAIN_FOR_HOUR`]), so what is shown is what is granted.
#[frb(ignore)]
pub fn answer_of(allow: bool, scope: UiScope, reach: UiReach) -> ApprovalAnswer {
    match (allow, reach) {
        (true, UiReach::Page) => ApprovalAnswer::Allow(scope.into()),
        (true, UiReach::Site) => match scope {
            UiScope::Once => ApprovalAnswer::AllowSite(GrantScope::OneHour),
            s => ApprovalAnswer::AllowSite(s.into()),
        },
        (true, UiReach::SiteAndSubdomains) => match scope {
            UiScope::Once => ApprovalAnswer::AllowSubdomains(GrantScope::OneHour),
            s => ApprovalAnswer::AllowSubdomains(s.into()),
        },
        (false, _) => ApprovalAnswer::Deny(scope.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_of_each_reach() {
        let cases = [
            (
                true,
                UiReach::Page,
                ApprovalAnswer::Allow(GrantScope::OneHour),
            ),
            (
                true,
                UiReach::Site,
                ApprovalAnswer::AllowSite(GrantScope::OneHour),
            ),
            (
                true,
                UiReach::SiteAndSubdomains,
                ApprovalAnswer::AllowSubdomains(GrantScope::OneHour),
            ),
            (
                false,
                UiReach::SiteAndSubdomains,
                ApprovalAnswer::Deny(GrantScope::OneHour),
            ),
            (
                false,
                UiReach::Page,
                ApprovalAnswer::Deny(GrantScope::OneHour),
            ),
        ];
        assert_eq!(
            answer_of(true, UiScope::Once, UiReach::Site),
            ApprovalAnswer::AllowSite(GrantScope::OneHour),
            "the site button never answers Once"
        );
        assert_eq!(
            answer_of(true, UiScope::Once, UiReach::SiteAndSubdomains),
            ApprovalAnswer::AllowSubdomains(GrantScope::OneHour)
        );
        assert_eq!(
            answer_of(true, UiScope::Once, UiReach::Page),
            ApprovalAnswer::Allow(GrantScope::Once)
        );
        assert_eq!(
            answer_of(true, UiScope::Always, UiReach::Site),
            ApprovalAnswer::AllowSite(GrantScope::Always)
        );
        for (allow, reach, want) in cases {
            assert_eq!(
                answer_of(allow, UiScope::OneHour, reach),
                want,
                "{allow} {reach:?}"
            );
        }
    }
}
