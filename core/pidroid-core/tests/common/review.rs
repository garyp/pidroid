//! The extension reviews of a running app, as tests read and answer them.

use crate::common::ByKind;
use std::ops::Deref;
use std::time::Duration;

use pidroid_core::app::App;
use pidroid_core::ext::proposal::ProposalCard;
use pidroid_core::ui::api::types::UiReview;
use pidroid_core::ui::Answer;

/// A waiting extension proposal: the card the app draws, and the stored card it was drawn from.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub id: String,
    pub conversation_id: Option<String>,
    pub call_id: Option<String>,
    pub created_ms: Option<i64>,
    pub ui: UiReview,
    /// The whole diff the card's screen pages, one line each.
    pub diff: String,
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
    let card: ProposalCard = serde_json::from_str(&json).unwrap();
    let diff = app
        .with_agent(async |a| a.extensions().debug_card_diff(&card.diff_digest))
        .await
        .unwrap();
    Proposal {
        id: review.id.clone(),
        conversation_id: review.conversation_id.clone(),
        call_id: review.call_id.clone(),
        created_ms: review.created_ms,
        ui: review.clone(),
        diff,
        card,
    }
}

/// The proposals the Inbox shows, once there are `n`.
pub async fn proposals(app: &App, n: usize) -> Vec<Proposal> {
    let mut inbox = app.watch_inbox();
    let seen = tokio::time::timeout(
        Duration::from_secs(30),
        inbox.wait_for(|i| i.reviews().len() == n),
    )
    .await
    .unwrap_or_else(|_| panic!("{n} reviews within 30 s: {:?}", app.watch_inbox().borrow()))
    .expect("the app is alive")
    .clone();
    let mut out = vec![];
    for review in &seen.reviews() {
        out.push(proposal(app, review).await);
    }
    out
}

/// Answers review `id`, and for a yes waits until it was applied (or, for an id the Inbox never shows, refused). `Err`: the refusal, or why it returned to waiting.
pub async fn answer(app: &App, id: impl Into<String>, accept: bool) -> Result<(), String> {
    let id = id.into();
    let mut inbox = app.watch_inbox();
    // Just after a start the Inbox may not hold the card yet.
    let before = tokio::time::timeout(
        Duration::from_secs(10),
        inbox.wait_for(|i| i.reviews().iter().any(|r| r.id == id)),
    )
    .await
    .ok()
    .and_then(|i| {
        let i = i.expect("the app is alive");
        i.reviews()
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.reason.clone())
    });
    let card_digest = app
        .watch_inbox()
        .borrow()
        .reviews()
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.card_digest.clone())
        .unwrap_or_default();
    app.answer_ask(
        &id,
        Answer::Review {
            accept,
            card_digest,
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    if !accept {
        return Ok(());
    }
    let settled = tokio::time::timeout(
        Duration::from_secs(30),
        inbox.wait_for(|i| {
            i.reviews()
                .iter()
                .find(|r| r.id == id)
                // A second attempt is only seen to end when the review goes or fails otherwise.
                .is_none_or(|r| !r.applying && r.reason.is_some() && r.reason != before)
        }),
    )
    .await
    .expect("applied within 30 s")
    .expect("the app is alive")
    .clone();
    match settled.reviews().iter().find(|r| r.id == id) {
        Some(r) => Err(r.reason.clone().unwrap_or_default()),
        None => Ok(()),
    }
}
