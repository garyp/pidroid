//! The extension reviews of a running app, as tests read and answer them.

use std::ops::Deref;
use std::time::Duration;

use pidroid_core::app::App;
use pidroid_core::ext::proposal::ProposalCard;
use pidroid_core::ui::api::types::UiReview;

/// A waiting extension proposal: the card the app draws, and the stored card it was drawn from.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub id: String,
    pub conversation_id: Option<String>,
    pub call_id: Option<String>,
    pub created_ms: Option<i64>,
    pub ui: UiReview,
    card: ProposalCard,
}

impl Deref for Proposal {
    type Target = ProposalCard;

    fn deref(&self) -> &ProposalCard {
        &self.card
    }
}

/// `review` with its stored card.
pub async fn proposal(app: &App, review: &UiReview) -> Proposal {
    let id = review.id.clone();
    let json = app
        .with_agent(async |a| a.extensions().proposal_card(&id))
        .await
        .unwrap()
        .unwrap();
    Proposal {
        id: review.id.clone(),
        conversation_id: review.conversation_id.clone(),
        call_id: review.call_id.clone(),
        created_ms: review.created_ms,
        ui: review.clone(),
        card: serde_json::from_str(&json).unwrap(),
    }
}

/// Answers review `id`, and for a yes waits until it was applied. `Err`: the refusal, or why it returned to waiting.
pub async fn answer(app: &App, id: impl Into<String>, accept: bool) -> Result<(), String> {
    let id = id.into();
    app.answer_review(id.clone(), accept)
        .await
        .map_err(|e| e.to_string())?;
    if !accept {
        return Ok(());
    }
    let mut inbox = app.watch_inbox();
    let settled = tokio::time::timeout(
        Duration::from_secs(30),
        inbox.wait_for(|i| {
            i.reviews
                .iter()
                .find(|r| r.id == id)
                .is_none_or(|r| !r.applying && r.reason.is_some())
        }),
    )
    .await
    .expect("applied within 30 s")
    .expect("the app is alive")
    .clone();
    match settled.reviews.iter().find(|r| r.id == id) {
        Some(r) => Err(r.reason.clone().unwrap_or_default()),
        None => Ok(()),
    }
}
