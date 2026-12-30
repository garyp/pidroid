//! The pending source change as `policy.db` keeps it: the review of kind `source` in the `reviews` table
//! ([`crate::review`]), of which there is at most one, so it outlives the process. The files are not stored;
//! [`super::proposal_recovery`] reads them again from Rust's own copy of the repository and checks them against the
//! stored digest.
//!
//! | `reviews` column | Content |
//! |---|---|
//! | `id` | [`StagedSource::id`], also [`SourceCard::id`] |
//! | `version` | the proposed commit |
//! | `digest` | the overlay digest, hex |
//! | `base` | the base commit and the active generation (`-`: none), a space between; or [`LEGACY_BASE`] |
//! | `card_json` | while the candidate is built and tested: a [`Record`]; then the [`SourceCard`] |
//!
//! A proposal being evaluated is preparing, one whose card waits has a waiting ask, and one the user approved has an
//! answered ask until its install ends.

use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::Transaction;
use serde::{Deserialize, Serialize};

use super::card::SourceCard;
use super::proposal::StagedSource;
use crate::policy::{PolicyError, PolicyStore};
use crate::review::{self, diff, Origin, Review};

/// The kind, and the one item, of an own-code review.
pub(crate) const REVIEW_KIND: &str = "source";

/// The `base` of a row an earlier release's proposal was migrated to ([`crate::policy`]). It names no base and the
/// row has no card: start-up only withdraws it.
const LEGACY_BASE: &str = "2.5.0";

/// What the conversation that proposed a dismissed change is told, and the line it shows.
const DISMISSED_NOTE: &str =
    "The user dismissed your proposed change to PiDroid's code. It was not installed.";
const DISMISSED_LINE: &str = "You dismissed the change to PiDroid's code.";

/// How far the stored proposal got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// Its candidate is being built and tested; no card shows.
    Evaluating,
    /// Its card waits for the user.
    Waiting,
    /// The user answered Install; the install waits.
    Approved,
}

/// The stored row.
#[derive(Debug)]
pub(crate) struct Row {
    pub id: String,
    pub origin: Origin,
    /// An earlier release's proposal: only `digest` says what it was.
    pub legacy: bool,
    pub state: State,
    pub description: String,
    pub commit: String,
    /// Hex.
    pub digest: String,
    pub based_on: Option<u64>,
    pub base_commit: String,
    pub messages: Vec<String>,
    pub unlisted_commits: usize,
    pub outside_src: usize,
    /// The card, in every state but [`State::Evaluating`].
    pub card: Option<SourceCard>,
}

/// What a proposal without a card keeps besides the columns.
#[derive(Serialize, Deserialize)]
struct Record {
    description: String,
    messages: Vec<String>,
    #[serde(default)]
    unlisted_commits: usize,
    outside_src: usize,
}

/// The own-code review in `policy.db`, and the spools of the diffs its cards show.
#[derive(Clone)]
pub(crate) struct ProposalStore {
    policy: Arc<PolicyStore>,
    /// Where the spools are ([`crate::review::diff`]).
    diffs: PathBuf,
}

fn not_stored() -> PolicyError {
    PolicyError::Corrupt("the pending source change is not stored".into())
}

/// The stored own-code reviews: one, unless the database was tampered with.
fn all(tx: &Transaction<'_>) -> Result<Vec<Review>, PolicyError> {
    let mut all = review::all(tx)?;
    all.retain(|r| r.kind == REVIEW_KIND);
    Ok(all)
}

/// The name of the spool the card `review` shows.
fn spool_of(review: &Review) -> Option<String> {
    let card: serde_json::Value = serde_json::from_str(review.card_json.as_deref()?).ok()?;
    Some(card.get("diff_digest")?.as_str()?.to_owned())
}

/// Ends `reviews`, returning the spools their cards showed, to remove once the transaction is in.
fn end(tx: &Transaction<'_>, reviews: &[Review]) -> Result<Vec<String>, PolicyError> {
    for r in reviews {
        review::delete(tx, &r.id)?;
    }
    Ok(reviews.iter().filter_map(spool_of).collect())
}

impl ProposalStore {
    pub fn new(policy: Arc<PolicyStore>, diffs: PathBuf) -> Self {
        Self { policy, diffs }
    }

    fn drop_spools(&self, digests: Vec<String>) {
        for digest in digests {
            diff::remove(&self.diffs, &digest);
        }
    }

    /// Replaces the stored proposal with `staged`, in [`State::Evaluating`]. The earlier card goes, and the new one
    /// will say it replaced it.
    pub fn stage(&self, staged: &StagedSource) -> Result<(), PolicyError> {
        let record = json(&Record {
            description: staged.description.clone(),
            messages: staged.proposed.messages.clone(),
            unlisted_commits: staged.proposed.unlisted_commits,
            outside_src: staged.proposed.outside_src,
        })?;
        let digest = crate::ext::store::hex(&staged.proposed.digest);
        let generation = staged
            .based_on
            .map_or_else(|| "-".to_owned(), |g| g.to_string());
        let base = format!("{} {generation}", staged.base_commit);
        let spools = self.policy.with_tx(|tx| {
            let earlier = all(tx)?;
            let replaced = earlier
                .iter()
                .any(|r| r.replaced || r.state != review::State::Preparing);
            let spools = end(tx, &earlier)?;
            review::begin(
                tx,
                &review::New {
                    id: &staged.id,
                    kind: REVIEW_KIND,
                    item: REVIEW_KIND,
                    version: &staged.proposed.commit,
                    digest: &digest,
                    stamp: "",
                    origin: &staged.origin,
                    created_ms: crate::policy::now_ms(),
                    base: &base,
                    card_json: Some(&record),
                },
            )?;
            if replaced {
                review::replaced(tx, &staged.id)?;
            }
            Ok(spools)
        })?;
        self.drop_spools(spools);
        Ok(())
    }

    /// Records that `card` shows and waits for the user.
    pub fn show(&self, card: &SourceCard) -> Result<(), PolicyError> {
        let body = json(card)?;
        self.policy.with_tx(|tx| {
            let stored = review::get(tx, &card.id)?.ok_or_else(not_stored)?;
            review::ready(tx, &card.id, &body, &stored.base, "")?;
            Ok(())
        })
    }

    /// Replaces the waiting card with `card`, which is of the same proposal.
    pub fn recard(&self, card: &SourceCard) -> Result<(), PolicyError> {
        let body = json(card)?;
        self.policy.with_tx(|tx| {
            let stored = review::get(tx, &card.id)?.ok_or_else(not_stored)?;
            review::recard(tx, &card.id, &body, &stored.base)
        })
    }

    /// Records the user's Install of card `id`.
    pub fn approve(&self, id: &str) -> Result<(), PolicyError> {
        self.policy.with_tx(|tx| {
            crate::asks::answered(tx, crate::asks::Kind::Review, id, None)?
                .map_err(|_| not_stored())
        })
    }

    /// Removes the proposal the user dismissed, and leaves the note for the conversation that made it.
    pub fn dismiss(&self, id: &str) -> Result<(), PolicyError> {
        let spools = self.policy.with_tx(|tx| {
            let Some(stored) = review::get(tx, id)? else {
                return Ok(Vec::new());
            };
            if let Some(conversation) = stored.origin.conversation.clone() {
                review::add_note(
                    tx,
                    &review::Note {
                        id: format!("review-{id}"),
                        conversation,
                        text: DISMISSED_NOTE.into(),
                        line: DISMISSED_LINE.into(),
                    },
                )?;
            }
            end(tx, &[stored])
        })?;
        self.drop_spools(spools);
        Ok(())
    }

    pub fn remove(&self) -> Result<(), PolicyError> {
        let spools = self.policy.with_tx(|tx| end(tx, &all(tx)?))?;
        self.drop_spools(spools);
        Ok(())
    }

    /// Removes the approval of card `card_id` once its install has ended; a proposal staged since then stays.
    pub fn remove_approved(&self, card_id: &str) -> Result<(), PolicyError> {
        let spools = self.policy.with_tx(|tx| {
            let approved = review::get(tx, card_id)?
                .filter(|r| r.kind == REVIEW_KIND && r.state == review::State::Applying);
            end(tx, approved.as_slice())
        })?;
        self.drop_spools(spools);
        Ok(())
    }

    /// The review of card `id`, if it is stored.
    pub fn review(&self, id: &str) -> Result<Option<Review>, PolicyError> {
        self.policy.with_tx(|tx| review::get(tx, id))
    }

    /// The stored proposal. A row that cannot be read is [`PolicyError::Corrupt`].
    pub fn load(&self) -> Result<Option<Row>, PolicyError> {
        let Some(stored) = self.policy.with_tx(all)?.pop() else {
            return Ok(None);
        };
        read(stored).map(Some)
    }
}

fn read(stored: Review) -> Result<Row, PolicyError> {
    let corrupt = |what: &str| PolicyError::Corrupt(format!("the pending source change: {what}"));
    let state = match stored.state {
        review::State::Preparing => State::Evaluating,
        review::State::Waiting => State::Waiting,
        review::State::Applying => State::Approved,
    };
    let mut row = Row {
        id: stored.id,
        origin: stored.origin,
        legacy: stored.base == LEGACY_BASE,
        state,
        description: String::new(),
        commit: stored.version,
        digest: stored.digest,
        based_on: None,
        base_commit: String::new(),
        messages: Vec::new(),
        unlisted_commits: 0,
        outside_src: 0,
        card: None,
    };
    if row.legacy {
        return Ok(row);
    }
    let (base_commit, generation) = stored.base.split_once(' ').ok_or_else(|| corrupt("base"))?;
    row.base_commit = base_commit.to_owned();
    row.based_on = match generation {
        "-" => None,
        g => Some(g.parse().map_err(|_| corrupt("base"))?),
    };
    let body = stored.card_json.ok_or_else(|| corrupt("card"))?;
    if state == State::Evaluating {
        let record: Record = serde_json::from_str(&body).map_err(|_| corrupt("record"))?;
        row.description = record.description;
        row.messages = record.messages;
        row.unlisted_commits = record.unlisted_commits;
        row.outside_src = record.outside_src;
    } else {
        let card: SourceCard = serde_json::from_str(&body).map_err(|_| corrupt("card"))?;
        row.description = card.description.clone();
        row.messages = card.messages.clone();
        row.unlisted_commits =
            usize::try_from(card.unlisted_commits).map_err(|_| corrupt("unlisted_commits"))?;
        row.outside_src = usize::try_from(card.outside_src).map_err(|_| corrupt("outside_src"))?;
        row.card = Some(card);
    }
    Ok(row)
}

fn json(value: &impl serde::Serialize) -> Result<String, PolicyError> {
    serde_json::to_string(value).map_err(|e| PolicyError::Corrupt(e.to_string()))
}
