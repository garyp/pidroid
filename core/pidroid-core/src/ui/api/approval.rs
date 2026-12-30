//! The only way an answer of the user's to something that waits (an approval, an extension's dialog, a review)
//! enters: the trusted UI. The runtime has no path here (spec §7.3).

use flutter_rust_bridge::frb;

use crate::app::AppError;
use crate::broker::ApprovalAnswer;
use crate::ui::api::types::{UiAnswer, UiReach, UiScope};
use crate::ui::api::{run, UiError};
use crate::ui::Answer;

/// Answers what waits under `id`: an approval's id, a dialog's `<run_id>:<n>` ([`UiCustomInput`]) or a review's.
/// Throws `invalid` for an `answer` that does not have exactly one part.
///
/// - `approval`: allow or deny, for `scope`. With `allow`, `reach` says what it
///   covers: the request ([`UiReach::Page`]), its whole site ([`ApprovalAnswer::AllowSite`];
///   `invalid` on a card whose `site_allowed` is false) or the site's registrable domain and its
///   subdomains ([`ApprovalAnswer::AllowSubdomains`]; `invalid` on a card without a `domain`).
///   With [`UiReach::Wider`], on a card whose extension offers a wider scope, `allow` or deny
///   takes that scope ([`ApprovalAnswer::AllowWider`], [`ApprovalAnswer::DenyWider`]; `invalid`
///   for Once or on a card without one). A deny ignores any other `reach`. With `picked`, on a picker card, allows
///   those items, each its own grant: `invalid` for a card without a picker, no item, more than the card allows, or an
///   id it does not offer (a covered item included). A second answer is `already_answered`, which the UI treats as
///   done.
/// - `dialog`: `invalid` when that dialog is not the one its conversation shows now (answered already, or its run
///   ended), and for a malformed action.
/// - `review`: with `accept`, returns once it is being applied (the outcome shows on the card); otherwise the
///   assistant that made the proposal is told. `invalid` when it was answered or replaced, or its card was built again
///   since the user saw it.
///
/// [`UiCustomInput`]: crate::ui::api::types::UiCustomInput
pub async fn answer_ask(id: String, answer: UiAnswer) -> Result<(), UiError> {
    run(move |app| async move { app.answer_ask(&id, parse_answer(answer)?).await }).await
}

/// **Stop** on a review that is being installed: its download, build or test ends, nothing is installed, and it waits
/// again. Once the version is being placed, or with nothing under way, it does nothing.
pub async fn stop_review(id: String) -> Result<(), UiError> {
    run(move |app| async move {
        app.stop_apply(&id);
        Ok(())
    })
    .await
}

fn parse_answer(answer: UiAnswer) -> Result<Answer, AppError> {
    let invalid = |why: &str| AppError::Invalid(why.into());
    Ok(match answer {
        UiAnswer {
            approval: Some(a),
            dialog: None,
            review: None,
        } => match a.picked {
            Some(_) if !a.allow => return Err(invalid("a pick is an allow")),
            Some(ids) => Answer::Picked {
                scope: a.scope.into(),
                ids,
            },
            None => Answer::Approval(answer_of(a.allow, a.scope, a.reach)),
        },
        UiAnswer {
            approval: None,
            dialog: Some(d),
            review: None,
        } => Answer::Dialog(
            d.action_json
                .map(|json| {
                    serde_json::from_str(&json).map_err(|_| invalid("an answer is a JSON action"))
                })
                .transpose()?,
        ),
        UiAnswer {
            approval: None,
            dialog: None,
            review: Some(r),
        } => Answer::Review {
            accept: r.accept,
            card_digest: r.card_digest,
        },
        _ => return Err(invalid("an answer is of one kind")),
    })
}

/// The broker's answer for a card's button.
#[frb(ignore)]
pub fn answer_of(allow: bool, scope: UiScope, reach: UiReach) -> ApprovalAnswer {
    match (allow, reach) {
        (true, UiReach::Page) => ApprovalAnswer::Allow(scope.into()),
        (true, UiReach::Site) => ApprovalAnswer::AllowSite(scope.into()),
        (true, UiReach::SiteAndSubdomains) => ApprovalAnswer::AllowSubdomains(scope.into()),
        (true, UiReach::Wider) => ApprovalAnswer::AllowWider(scope.into()),
        (false, UiReach::Wider) => ApprovalAnswer::DenyWider(scope.into()),
        (false, _) => ApprovalAnswer::Deny(scope.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::GrantScope;
    use crate::ui::api::types::{UiApprovalAnswer, UiDialogAnswer, UiReviewAnswer};

    #[test]
    fn an_answer_is_of_exactly_one_kind() {
        let none = UiAnswer {
            approval: None,
            dialog: None,
            review: None,
        };
        let approval = |allow, picked: Option<Vec<String>>| UiAnswer {
            approval: Some(UiApprovalAnswer {
                allow,
                scope: UiScope::Always,
                reach: UiReach::Page,
                picked,
            }),
            ..none.clone()
        };
        let dialog = |json: Option<&str>| UiAnswer {
            dialog: Some(UiDialogAnswer {
                action_json: json.map(str::to_owned),
            }),
            ..none.clone()
        };
        let review = UiReviewAnswer {
            accept: true,
            card_digest: "d".into(),
        };
        assert_eq!(
            parse_answer(approval(true, None)).unwrap(),
            Answer::Approval(ApprovalAnswer::Allow(GrantScope::Always))
        );
        assert_eq!(
            parse_answer(approval(true, Some(vec!["1".into()]))).unwrap(),
            Answer::Picked {
                scope: GrantScope::Always,
                ids: vec!["1".into()]
            }
        );
        assert_eq!(parse_answer(dialog(None)).unwrap(), Answer::Dialog(None));
        assert_eq!(
            parse_answer(dialog(Some(r#"{"name":"ok"}"#))).unwrap(),
            Answer::Dialog(Some(serde_json::json!({"name": "ok"})))
        );
        assert_eq!(
            parse_answer(UiAnswer {
                review: Some(review.clone()),
                ..none.clone()
            })
            .unwrap(),
            Answer::Review {
                accept: true,
                card_digest: "d".into()
            }
        );
        for bad in [
            none.clone(),
            approval(false, Some(vec![])),
            dialog(Some("not json")),
            UiAnswer {
                review: Some(review),
                ..dialog(None)
            },
        ] {
            assert!(matches!(parse_answer(bad), Err(AppError::Invalid(_))));
        }
    }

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
            (
                true,
                UiReach::Wider,
                ApprovalAnswer::AllowWider(GrantScope::OneHour),
            ),
            (
                false,
                UiReach::Wider,
                ApprovalAnswer::DenyWider(GrantScope::OneHour),
            ),
        ];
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
