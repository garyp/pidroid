//! The pending source change as `policy.db` keeps it (table `source_proposals`), so it outlives the process: what was
//! pinned, how far it got and the card the user was shown. The files are not stored; [`super::proposal_recovery`] reads
//! them again from Rust's own copy of the repository and checks them against the stored digest.

use std::sync::Arc;

use rusqlite::{params, OptionalExtension};

use super::card::SourceCard;
use super::proposal::StagedSource;
use crate::policy::{PolicyError, PolicyStore};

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

impl State {
    fn as_str(self) -> &'static str {
        match self {
            Self::Evaluating => "evaluating",
            Self::Waiting => "waiting",
            Self::Approved => "approved",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Self::Evaluating, Self::Waiting, Self::Approved]
            .into_iter()
            .find(|state| state.as_str() == s)
    }
}

/// The stored row.
#[derive(Debug)]
pub(crate) struct Row {
    pub state: State,
    pub description: String,
    pub commit: String,
    /// Hex.
    pub digest: String,
    pub based_on: Option<u64>,
    pub base_commit: String,
    pub messages: Vec<String>,
    pub outside_src: usize,
    /// The card, in every state but [`State::Evaluating`].
    pub card: Option<SourceCard>,
}

/// The one row of `source_proposals`.
#[derive(Clone)]
pub(crate) struct ProposalStore(Arc<PolicyStore>);

impl ProposalStore {
    pub fn new(policy: Arc<PolicyStore>) -> Self {
        Self(policy)
    }

    /// Replaces the row with `staged`, in [`State::Evaluating`].
    pub fn stage(&self, staged: &StagedSource) -> Result<(), PolicyError> {
        let messages = json(&staged.proposed.messages)?;
        let digest = crate::ext::store::hex(&staged.proposed.digest);
        self.0.with_tx(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO source_proposals(slot, state, description, commit_id, digest, based_on, \
                 base_commit, messages_json, outside_src) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    State::Evaluating.as_str(),
                    staged.description,
                    staged.proposed.commit,
                    digest,
                    staged.based_on.map(|g| g as i64),
                    staged.base_commit,
                    messages,
                    staged.proposed.outside_src as i64,
                ],
            )?;
            Ok(())
        })
    }

    /// Records that `card` shows and waits for the user.
    pub fn show(&self, card: &SourceCard) -> Result<(), PolicyError> {
        let body = json(card)?;
        self.update(
            "UPDATE source_proposals SET state = ?1, card_id = ?2, card_json = ?3",
            params![State::Waiting.as_str(), card.id, body],
        )
    }

    /// Records the user's Install.
    pub fn approve(&self) -> Result<(), PolicyError> {
        self.update(
            "UPDATE source_proposals SET state = ?1",
            params![State::Approved.as_str()],
        )
    }

    fn update(&self, sql: &str, values: impl rusqlite::Params) -> Result<(), PolicyError> {
        self.0.with_tx(|tx| match tx.execute(sql, values)? {
            1 => Ok(()),
            _ => Err(PolicyError::Corrupt(
                "the pending source change is not stored".into(),
            )),
        })
    }

    pub fn remove(&self) -> Result<(), PolicyError> {
        self.0.with_tx(|tx| {
            tx.execute("DELETE FROM source_proposals", [])?;
            Ok(())
        })
    }

    /// Removes the approval of card `card_id` once its install has ended; a proposal staged since then stays.
    pub fn remove_approved(&self, card_id: &str) -> Result<(), PolicyError> {
        self.0.with_tx(|tx| {
            tx.execute(
                "DELETE FROM source_proposals WHERE state = ?1 AND card_id = ?2",
                params![State::Approved.as_str(), card_id],
            )?;
            Ok(())
        })
    }

    /// The stored proposal. A row that cannot be read is [`PolicyError::Corrupt`].
    pub fn load(&self) -> Result<Option<Row>, PolicyError> {
        self.0.with_tx(|tx| {
            let raw = tx
                .query_row(
                    "SELECT state, description, commit_id, digest, based_on, base_commit, messages_json, \
                     outside_src, card_json FROM source_proposals",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, Option<i64>>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, i64>(7)?,
                            r.get::<_, Option<String>>(8)?,
                        ))
                    },
                )
                .optional()?;
            let Some((state, description, commit, digest, based_on, base_commit, messages, outside, card)) = raw
            else {
                return Ok(None);
            };
            let corrupt = |what: &str| PolicyError::Corrupt(format!("the pending source change: {what}"));
            let state = State::parse(&state).ok_or_else(|| corrupt("state"))?;
            let card: Option<SourceCard> = card
                .map(|c| serde_json::from_str(&c).map_err(|_| corrupt("card")))
                .transpose()?;
            if card.is_none() != (state == State::Evaluating) {
                return Err(corrupt("card"));
            }
            Ok(Some(Row {
                state,
                description,
                commit,
                digest,
                based_on: based_on.map(|g| g as u64),
                base_commit,
                messages: serde_json::from_str(&messages).map_err(|_| corrupt("messages"))?,
                outside_src: usize::try_from(outside).map_err(|_| corrupt("outside_src"))?,
                card,
            }))
        })
    }
}

fn json(value: &impl serde::Serialize) -> Result<String, PolicyError> {
    serde_json::to_string(value).map_err(|e| PolicyError::Corrupt(e.to_string()))
}
