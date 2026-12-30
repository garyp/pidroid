//! The `reviews` table: one row for each thing the user is asked to review (reviewed-change design, section 4.1). Only
//! this module writes SQL for it. Every function takes the caller's transaction, so a kind can end a review in the same
//! commit as what the review changes. Whether a review waits or is being applied is its row in [`crate::asks`], which
//! these functions keep in step.

use rusqlite::{params, OptionalExtension, Transaction};

use crate::asks;
use crate::jsbuild::overlay::hex_sha256;
use crate::policy::PolicyError;

/// How far a review is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Rust is snapshotting and the kind is checking: no card shows.
    Preparing,
    /// The card is shown, or has still to be built from the staged files (then there is no ask yet).
    Waiting,
    /// The user answered yes and the kind is doing its work.
    Applying,
}

/// Where a review was proposed: the card also shows there, and the conversation is told when it is declined.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    pub conversation: Option<String>,
    /// The proposing tool call's id, as the runtime reported it: it only places the card.
    pub call_id: Option<String>,
}

/// A row of `reviews`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub id: String,
    /// The kind that prepares, describes and applies it.
    pub kind: String,
    /// What would change, unique among the kind's waiting reviews.
    pub item: String,
    pub state: State,
    pub version: String,
    /// The snapshot's digest, hex.
    pub digest: String,
    /// The kind's card, `None` until prepared.
    pub card_json: Option<String>,
    /// What the card was built against, in the kind's own form.
    pub base: String,
    /// What the checks last ran under, in the kind's own form; empty before they have.
    pub stamp: String,
    /// Why the last attempt failed, in words for the user.
    pub reason: Option<String>,
    /// Trying again can help.
    pub retry: bool,
    /// It cannot be applied; only dismissing it is left.
    pub blocked: bool,
    /// It took the place of an earlier waiting proposal for the same item.
    pub replaced: bool,
    /// How often the user has said yes.
    pub attempts: i64,
    pub origin: Origin,
    pub created_ms: i64,
}

impl Review {
    /// What an answer to the card names it by, so that it is an answer to what the user saw: the SHA-256 of
    /// `card_json`, hex. Empty without a card.
    pub fn card_digest(&self) -> String {
        self.card_json
            .as_deref()
            .map(|card| hex_sha256(card.as_bytes()))
            .unwrap_or_default()
    }
}

/// What [`begin`] stores.
pub struct New<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub item: &'a str,
    pub version: &'a str,
    pub digest: &'a str,
    pub stamp: &'a str,
    pub origin: &'a Origin,
    pub created_ms: i64,
    /// What the card is to be compared with, in the kind's own form; empty until [`ready`] says.
    pub base: &'a str,
    /// What the kind keeps of the review until its card is built.
    pub card_json: Option<&'a str>,
}

/// Adds a review being prepared. It leaves the item's waiting review alone until it is [`ready`].
pub fn begin(tx: &Transaction<'_>, new: &New<'_>) -> Result<(), PolicyError> {
    tx.execute(
        "INSERT INTO reviews(id, kind, item, preparing, version, digest, stamp, conversation, call_id, created_ms, \
         base, card_json) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            new.id,
            new.kind,
            new.item,
            new.version,
            new.digest,
            new.stamp,
            new.origin.conversation,
            new.origin.call_id,
            new.created_ms,
            new.base,
            new.card_json
        ],
    )?;
    Ok(())
}

/// Puts review `id` up for the user with `card_json`, and removes the item's other waiting reviews, returning their ids
/// (the kind removes their files). The one that took another's place says so.
pub fn ready(
    tx: &Transaction<'_>,
    id: &str,
    card_json: &str,
    base: &str,
    stamp: &str,
) -> Result<Vec<String>, PolicyError> {
    let Some(review) = get(tx, id)? else {
        return Ok(vec![]);
    };
    if review.state == State::Applying {
        return Ok(vec![]);
    }
    let others = others_waiting(tx, &review)?;
    for old in &others {
        delete(tx, old)?;
    }
    tx.execute(
        "UPDATE reviews SET preparing = 0, card_json = ?2, base = ?3, stamp = ?4, reason = NULL, retry = 0, \
         blocked = 0, replaced = replaced OR ?5 WHERE id = ?1",
        params![id, card_json, base, stamp, !others.is_empty()],
    )?;
    asks::asked(
        tx,
        asks::New {
            kind: asks::Kind::Review,
            id,
            task: None,
            conversation: review.origin.conversation.as_deref(),
            created_ms: Some(review.created_ms),
            surface: None,
        },
    )?;
    Ok(others)
}

/// Marks review `id` as having taken the place of an earlier one.
pub fn replaced(tx: &Transaction<'_>, id: &str) -> Result<(), PolicyError> {
    tx.execute("UPDATE reviews SET replaced = 1 WHERE id = ?1", [id])?;
    Ok(())
}

/// The ids of the other reviews of `review`'s item that wait.
fn others_waiting(tx: &Transaction<'_>, review: &Review) -> Result<Vec<String>, PolicyError> {
    Ok(all(tx)?
        .into_iter()
        .filter(|r| {
            r.state == State::Waiting
                && r.id != review.id
                && (&r.kind, &r.item) == (&review.kind, &review.item)
        })
        .map(|r| r.id)
        .collect())
}

/// Whether review `id` waits.
fn waits(tx: &Transaction<'_>, id: &str) -> Result<bool, PolicyError> {
    Ok(get(tx, id)?.is_some_and(|r| r.state == State::Waiting))
}

pub fn get(tx: &Transaction<'_>, id: &str) -> Result<Option<Review>, PolicyError> {
    Ok(tx
        .query_row(
            &format!("SELECT {COLUMNS} FROM {FROM} WHERE reviews.id = ?1"),
            [id],
            read_row,
        )
        .optional()?)
}

/// Every review, oldest first.
pub fn all(tx: &Transaction<'_>) -> Result<Vec<Review>, PolicyError> {
    Ok(tx
        .prepare(&format!(
            "SELECT {COLUMNS} FROM {FROM} ORDER BY reviews.created_ms, reviews.id"
        ))?
        .query_map([], read_row)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Ends review `id`, whatever its state.
pub fn delete(tx: &Transaction<'_>, id: &str) -> Result<(), PolicyError> {
    asks::ended(tx, asks::Kind::Review, id)?;
    tx.execute("DELETE FROM reviews WHERE id = ?1", [id])?;
    Ok(())
}

/// Replaces the card of a waiting review, keeping why it failed or is blocked.
pub fn recard(
    tx: &Transaction<'_>,
    id: &str,
    card_json: &str,
    base: &str,
) -> Result<(), PolicyError> {
    if waits(tx, id)? {
        tx.execute(
            "UPDATE reviews SET card_json = ?2, base = ?3 WHERE id = ?1",
            params![id, card_json, base],
        )?;
    }
    Ok(())
}

/// What a yes on a review came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// It is applying.
    Started,
    /// It cannot be applied: it was answered, replaced or withdrawn, or is blocked.
    Gone,
    /// Its card is not the one the user answered.
    Changed,
}

/// Moves a waiting review that can be applied to applying, if its card is still the one with `card_digest`
/// ([`Review::card_digest`]).
pub fn start_apply(
    tx: &Transaction<'_>,
    id: &str,
    card_digest: &str,
) -> Result<Start, PolicyError> {
    let Some(review) = get(tx, id)?.filter(|r| r.state == State::Waiting && !r.blocked) else {
        return Ok(Start::Gone);
    };
    if review.card_json.is_none() || review.card_digest() != card_digest {
        return Ok(Start::Changed);
    }
    if asks::answered(tx, asks::Kind::Review, id, None)?.is_err() {
        return Ok(Start::Gone);
    }
    tx.execute(
        "UPDATE reviews SET reason = NULL, attempts = attempts + 1 WHERE id = ?1",
        [id],
    )?;
    Ok(Start::Started)
}

/// Marks waiting review `id` as one that cannot be applied, with why.
pub fn block(tx: &Transaction<'_>, id: &str, reason: &str) -> Result<(), PolicyError> {
    if waits(tx, id)? {
        tx.execute(
            "UPDATE reviews SET reason = ?2, retry = 0, blocked = 1 WHERE id = ?1",
            params![id, reason],
        )?;
    }
    Ok(())
}

/// Returns review `id` to waiting with `reason`. With `blocked`, it can only be dismissed from now on. When a newer
/// proposal for the item already waits, `id` is replaced by it instead: `false`, and the kind removes its files.
pub fn fail(
    tx: &Transaction<'_>,
    id: &str,
    reason: &str,
    retry: bool,
    blocked: bool,
) -> Result<bool, PolicyError> {
    let Some(review) = get(tx, id)? else {
        return Ok(true);
    };
    let newer = others_waiting(tx, &review)?;
    if !newer.is_empty() {
        for id in newer {
            tx.execute("UPDATE reviews SET replaced = 1 WHERE id = ?1", [id])?;
        }
        delete(tx, id)?;
        return Ok(false);
    }
    asks::reopened(tx, asks::Kind::Review, id)?;
    tx.execute(
        "UPDATE reviews SET reason = ?2, retry = ?3, blocked = ?4 WHERE id = ?1",
        params![id, reason, retry, blocked],
    )?;
    Ok(true)
}

/// A note for a conversation, waiting to be delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Its own id: the delivery's request id, so each note arrives once.
    pub id: String,
    pub conversation: String,
    pub text: String,
    /// The line the conversation shows of it; empty: none.
    pub line: String,
}

pub fn add_note(tx: &Transaction<'_>, note: &Note) -> Result<(), PolicyError> {
    tx.execute(
        "INSERT INTO review_notes(id, conversation, text, line) VALUES (?1, ?2, ?3, ?4)",
        params![note.id, note.conversation, note.text, note.line],
    )?;
    Ok(())
}

pub fn notes(tx: &Transaction<'_>) -> Result<Vec<Note>, PolicyError> {
    Ok(tx
        .prepare("SELECT id, conversation, text, line FROM review_notes ORDER BY rowid")?
        .query_map([], |r| {
            Ok(Note {
                id: r.get(0)?,
                conversation: r.get(1)?,
                text: r.get(2)?,
                line: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// The note was delivered, or its conversation is gone.
pub fn drop_note(tx: &Transaction<'_>, id: &str) -> Result<(), PolicyError> {
    tx.execute("DELETE FROM review_notes WHERE id = ?1", [id])?;
    Ok(())
}

const COLUMNS: &str =
    "reviews.id, reviews.kind, item, preparing, version, digest, card_json, base, stamp, reason, retry, blocked, \
     replaced, reviews.conversation, call_id, reviews.created_ms, attempts, ifnull(asks.state = 'answered', 0)";

/// Every review with its ask, if it has one.
const FROM: &str = "reviews LEFT JOIN asks ON asks.kind = 'review' AND asks.id = reviews.id";

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Review> {
    let state = match (r.get(3)?, r.get(17)?) {
        (true, _) => State::Preparing,
        (false, true) => State::Applying,
        (false, false) => State::Waiting,
    };
    Ok(Review {
        id: r.get(0)?,
        kind: r.get(1)?,
        item: r.get(2)?,
        state,
        version: r.get(4)?,
        digest: r.get(5)?,
        card_json: r.get(6)?,
        base: r.get(7)?,
        stamp: r.get(8)?,
        reason: r.get(9)?,
        retry: r.get(10)?,
        blocked: r.get(11)?,
        replaced: r.get(12)?,
        origin: Origin {
            conversation: r.get(13)?,
            call_id: r.get(14)?,
        },
        created_ms: r.get(15)?,
        attempts: r.get(16)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::PolicyStore;

    /// Runs `body` in a transaction on a fresh `policy.db`.
    fn in_tx(body: impl FnOnce(&Transaction<'_>)) {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        policy
            .with_tx(|tx| {
                body(tx);
                Ok(())
            })
            .unwrap();
    }

    fn add(tx: &Transaction<'_>, id: &str, item: &str) {
        let origin = Origin::default();
        begin(
            tx,
            &New {
                id,
                kind: "extension",
                item,
                version: "1",
                digest: "d",
                stamp: "s",
                origin: &origin,
                created_ms: 1,
                base: "",
                card_json: None,
            },
        )
        .unwrap();
    }

    fn row(tx: &Transaction<'_>, id: &str) -> Review {
        get(tx, id).unwrap().unwrap()
    }

    #[test]
    fn ready_replaces_the_waiting_one_and_says_so() {
        in_tx(|tx| {
            add(tx, "a", "x");
            add(tx, "other", "y");
            assert!(ready(tx, "a", "{}", "", "s").unwrap().is_empty());
            assert!(!row(tx, "a").replaced);
            ready(tx, "other", "{}", "", "s").unwrap();
            add(tx, "b", "x");
            // Still being prepared: the older one waits.
            assert_eq!(row(tx, "a").state, State::Waiting);
            assert_eq!(ready(tx, "b", "{}", "", "s").unwrap(), ["a"]);
            assert!(get(tx, "a").unwrap().is_none());
            assert!(row(tx, "b").replaced);
            assert!(!row(tx, "other").replaced);
        });
    }

    #[test]
    fn start_apply_takes_only_a_waiting_review_that_can_be_applied() {
        in_tx(|tx| {
            add(tx, "a", "x");
            let start = |id: &str| start_apply(tx, id, &hex_sha256(b"{}")).unwrap();
            assert_eq!(start("a"), Start::Gone, "preparing");
            ready(tx, "a", "{}", "", "s").unwrap();
            assert_eq!(
                start_apply(tx, "a", &hex_sha256(b"[]")).unwrap(),
                Start::Changed
            );
            assert_eq!(start_apply(tx, "a", "").unwrap(), Start::Changed);
            assert_eq!(
                row(tx, "a").state,
                State::Waiting,
                "a refused answer changes nothing"
            );
            assert_eq!(start("a"), Start::Started);
            assert_eq!(start("a"), Start::Gone, "applying");
            assert_eq!(start("gone"), Start::Gone);
            assert!(fail(tx, "a", "no", false, true).unwrap());
            assert_eq!(start("a"), Start::Gone, "blocked");
        });
    }

    #[test]
    fn a_failure_returns_to_waiting_with_its_reason_unless_a_newer_one_waits() {
        in_tx(|tx| {
            add(tx, "a", "x");
            ready(tx, "a", "{}", "", "s").unwrap();
            start_apply(tx, "a", &hex_sha256(b"{}")).unwrap();
            assert!(fail(tx, "a", "the disk is full", true, false).unwrap());
            let a = row(tx, "a");
            assert_eq!(
                (a.state, a.reason.as_deref(), a.retry, a.blocked),
                (State::Waiting, Some("the disk is full"), true, false)
            );
            // A second try clears the reason; a newer proposal arrives while it applies.
            start_apply(tx, "a", &hex_sha256(b"{}")).unwrap();
            assert_eq!(row(tx, "a").reason, None);
            add(tx, "b", "x");
            assert!(ready(tx, "b", "{}", "", "s").unwrap().is_empty());
            assert!(!fail(tx, "a", "no", true, false).unwrap());
            assert!(get(tx, "a").unwrap().is_none());
            assert!(row(tx, "b").replaced);
        });
    }

    /// Something waits for the user exactly while a card can be answered.
    #[test]
    fn a_review_asks_from_its_card_to_its_end() {
        in_tx(|tx| {
            let ask = |id: &str| asks::state(tx, asks::Kind::Review, id).unwrap();
            add(tx, "a", "x");
            assert_eq!(ask("a"), None);
            ready(tx, "a", "{}", "", "s").unwrap();
            assert_eq!(ask("a"), Some(asks::State::Waiting));
            start_apply(tx, "a", &row(tx, "a").card_digest()).unwrap();
            assert_eq!(ask("a"), Some(asks::State::Answered));
            fail(tx, "a", "no", true, false).unwrap();
            assert_eq!(ask("a"), Some(asks::State::Waiting));
            add(tx, "b", "x");
            ready(tx, "b", "{}", "", "s").unwrap();
            assert_eq!(
                (ask("a"), ask("b")),
                (None, Some(asks::State::Waiting)),
                "replaced"
            );
            delete(tx, "b").unwrap();
            assert_eq!(ask("b"), None);
        });
    }
}
