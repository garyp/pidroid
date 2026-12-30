//! The review cards of the Inbox (`crate::review`): what each kind's stored card shows, and the user's answer.

use std::sync::Arc;

use crate::agent::Agent;
use crate::app::{App, AppError};
use crate::ext::proposal::ProposalCard;
use crate::ext::review::Extensions;
use crate::review::{self, Kind, Review, Start, State};
use crate::ui::api::types::{UiReview, UiReviewLine, UiReviewSection};

/// The warning of an extension's card.
const TRUST_WARNING: &str =
    "Install only code you trust. PiDroid refuses a call an extension changes after you approve \
                             it, but that does not stop an extension written to deceive PiDroid.";

/// The answer for a review that is no longer the one the user saw.
const GONE: &str = "That proposal was already answered or replaced.";
const CHANGED: &str = "This proposal changed since you saw it. Look at it again.";

fn line(text: impl Into<String>) -> UiReviewLine {
    UiReviewLine {
        text: text.into(),
        strong: false,
        framed: false,
        mono: false,
    }
}

fn framed(text: impl Into<String>) -> UiReviewLine {
    UiReviewLine {
        framed: true,
        ..line(text)
    }
}

fn section(key: &str, title: Option<&str>, lines: Vec<UiReviewLine>) -> UiReviewSection {
    UiReviewSection {
        key: key.into(),
        title: title.map(str::to_owned),
        lines,
    }
}

/// The groups of lines of each entry, a gap between them, its first line strong.
fn entries<'a>(groups: impl Iterator<Item = &'a [String]>) -> Vec<UiReviewLine> {
    let mut out: Vec<UiReviewLine> = vec![];
    for group in groups {
        if !out.is_empty() {
            out.push(line(""));
        }
        out.extend(group.iter().enumerate().map(|(i, t)| UiReviewLine {
            strong: i == 0,
            ..line(t)
        }));
    }
    out
}

/// The card of extension review `review`, whose stored card is `card`; `secrets` gives its secret entries' lines.
pub(crate) fn extension_card(
    review: &Review,
    card: ProposalCard,
    secrets: Vec<Vec<String>>,
) -> UiReview {
    // With the name turned off, the version it has is the diff's base alone.
    let title = match card.previous.as_ref().or(card.diff_base.as_ref()) {
        Some(previous) => format!("Update {} {previous} → {}?", card.name, card.version),
        None => format!("Install {} {}?", card.name, card.version),
    };
    let capabilities = if card.capabilities.is_empty() {
        vec![line("None")]
    } else {
        card.capabilities
            .iter()
            .map(|c| {
                // `+` added, `−` removed, a space when it is the same.
                let marker = match c.change.as_str() {
                    "added" => "+",
                    "removed" => "−",
                    _ => " ",
                };
                line(format!("{marker} {}: {}", c.tool, c.request))
            })
            .collect()
    };
    let mut sections = vec![];
    if card.diff_base.is_some() {
        let turns_on = if review.blocked {
            ""
        } else {
            " Installing this update turns it on."
        };
        let text = format!("{} is turned off.{turns_on}", card.name);
        let strong = UiReviewLine {
            strong: true,
            ..line(text)
        };
        sections.push(section("off", None, vec![strong]));
    }
    sections.push(section("capabilities", Some("Capabilities"), capabilities));
    if !card.providers.is_empty() {
        let lines = entries(card.providers.iter().map(|p| p.lines.as_slice()));
        sections.push(section("providers", Some("Model providers"), lines));
    }
    if !secrets.is_empty() {
        let lines = entries(secrets.iter().map(Vec::as_slice));
        sections.push(section("secrets", Some("Secrets"), lines));
    }
    sections.push(section(
        "files",
        None,
        vec![line(format!("Files: {}", card.files.len()))],
    ));

    let mut notes = vec![];
    if !card.skills.is_empty() || !card.skill_notes.is_empty() {
        let cut: Vec<_> = card.skills.iter().filter(|k| !k.shown_in_full).collect();
        let mut lines: Vec<UiReviewLine> = card
            .skills
            .iter()
            .map(|k| framed(format!("{}: {}", k.name, k.description)))
            .collect();
        if !card.skills.is_empty() {
            lines.push(line(if cut.is_empty() {
                "Installing adds these skills. Their files are shown above."
            } else {
                "Installing adds these skills."
            }));
        }
        if !cut.is_empty() {
            lines.push(line(
                "Too long to show here; review these in Settings → Skills after installing:",
            ));
            lines.extend(cut.iter().map(|k| framed(k.name.clone())));
        }
        if !card.skill_notes.is_empty() {
            lines.push(line("Left out"));
            lines.extend(card.skill_notes.iter().map(framed));
        }
        notes.push(section("skills", Some("Skills"), lines));
    }
    notes.push(section(
        "checks",
        None,
        vec![
            line(format!("Tests: {}", card.tests)),
            UiReviewLine {
                mono: true,
                ..line(format!("Digest: {}", card.digest12))
            },
        ],
    ));

    UiReview {
        id: review.id.clone(),
        card_digest: review.card_digest(),
        kind: review.kind.clone(),
        conversation_id: review.origin.conversation.clone(),
        call_id: review.origin.call_id.clone(),
        asks: "PiDroid asks".into(),
        title,
        says_label: "The extension says".into(),
        says: card.description,
        sections,
        diff: card.diff,
        diff_truncated: i64::try_from(card.diff_truncated).unwrap_or(i64::MAX),
        notes,
        warning: Some(TRUST_WARNING.into()),
        accept_label: "Install".into(),
        reason: review.reason.clone(),
        can_retry: review.retry,
        blocked: review.blocked,
        applying: review.state == State::Applying,
        attempt: review.attempts,
        replaced: review.replaced,
        created_ms: Some(review.created_ms),
    }
}

impl App {
    /// Answers review `id`, whose card had `card_digest` when the user saw it. `accept` moves it to applying and
    /// applies exactly its snapshot in the background: the outcome shows on the card, which leaves when it is in place
    /// and returns to waiting with the reason when it is not. Otherwise it ends and the proposing conversation is told.
    /// A review that is not waiting, or whose card is not the one the user saw or no longer stands, is
    /// [`AppError::Invalid`].
    pub(crate) fn answer_review_in(
        &self,
        slot: &Option<Agent>,
        id: &str,
        accept: bool,
        card_digest: &str,
    ) -> Result<(), AppError> {
        let agent = self.running(slot)?;
        let kind = Extensions { agent };
        let gone = || AppError::Invalid(GONE.into());
        let changed = || AppError::Invalid(CHANGED.into());
        let review = kind
            .reviews()
            .map_err(AppError::Failed)?
            .into_iter()
            .find(|r| r.id == id && r.state == State::Waiting)
            .ok_or_else(gone)?;
        if review.card_digest() != card_digest {
            return Err(changed());
        }
        if !accept {
            kind.dismiss(&review)
                .map_err(|e| AppError::Failed(e.to_string()))?;
            self.deliver_review_notes();
            return Ok(());
        }
        if !kind.stand(&review).map_err(AppError::Failed)? {
            self.deliver_review_notes();
            return Err(changed());
        }
        let started = agent
            .extensions()
            .start_apply(id, card_digest)
            .map_err(|e| AppError::Failed(e.to_string()))?;
        match started {
            Start::Started => {}
            Start::Gone => return Err(gone()),
            Start::Changed => return Err(changed()),
        }
        let Some(app) = self.arc() else {
            return Ok(());
        };
        tokio::spawn(async move {
            let slot = app.slot().await;
            // With no agent, the row stays applying, and the next start settles it.
            let Ok(agent) = app.running(&slot) else {
                return;
            };
            review::carry_out(&Extensions { agent }, &review).await;
            agent.deliver_review_notes().await;
        });
        Ok(())
    }

    /// Delivers the waiting notes to their conversations in the background.
    pub(crate) fn deliver_review_notes(&self) {
        let Some(app) = self.arc() else { return };
        tokio::spawn(async move {
            // Never `slot()`: background work does not reopen a suspended agent. The notes are stored, and the next
            // start delivers them.
            if let Some(agent) = app.agent.read().await.as_ref() {
                agent.deliver_review_notes().await;
            }
        });
    }

    /// After a start: settles the reviews as `left` by the last process, once the installed versions were re-tested.
    /// A start whose agent closed first leaves them to the next one.
    pub(crate) fn resume_reviews(self: &Arc<Self>, agent: &Agent, left: Vec<Review>) {
        let app = self.clone();
        let mut retested = agent.retests_done();
        let store = Arc::downgrade(agent.extensions());
        tokio::spawn(async move {
            // An error: the pass was aborted.
            if retested.changed().await.is_err() {
                return;
            }
            let slot = app.agent.read().await;
            let Some(agent) = slot
                .as_ref()
                .filter(|a| std::ptr::eq(Arc::as_ptr(a.extensions()), store.as_ptr()))
            else {
                return;
            };
            let kind = Extensions { agent };
            review::resume(&kind, left).await;
            kind.settle();
            agent.deliver_review_notes().await;
        });
    }
}
