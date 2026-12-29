//! The `reviews` table: one row for each thing the user is asked to review (reviewed-change design, section 4.1). Only
//! this module writes SQL for it. Every function takes the caller's transaction, so a kind can end a review in the same
//! commit as what the review changes.

use rusqlite::{params, OptionalExtension, Transaction};

use crate::policy::PolicyError;

/// A review's stored state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Rust is snapshotting and the kind is checking: no card shows.
    Preparing,
    /// The card is shown.
    Waiting,
    /// The user answered yes and the kind is doing its work.
    Applying,
}

impl State {
    fn parse(s: &str) -> Result<Self, PolicyError> {
        Ok(match s {
            "preparing" => State::Preparing,
            "waiting" => State::Waiting,
            "applying" => State::Applying,
            other => {
                return Err(PolicyError::Corrupt(format!(
                    "review state {other:?} is not one"
                )))
            }
        })
    }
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
}

/// Adds a review being prepared. It leaves the item's waiting review alone until it is [`ready`].
pub fn begin(tx: &Transaction<'_>, new: &New<'_>) -> Result<(), PolicyError> {
    tx.execute(
        "INSERT INTO reviews(id, kind, item, state, version, digest, stamp, conversation, call_id, created_ms) \
         VALUES (?1, ?2, ?3, 'preparing', ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            new.id,
            new.kind,
            new.item,
            new.version,
            new.digest,
            new.stamp,
            new.origin.conversation,
            new.origin.call_id,
            new.created_ms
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
    let others = tx
        .prepare("SELECT id FROM reviews WHERE kind = ?1 AND item = ?2 AND state = 'waiting' AND id <> ?3")?
        .query_map(params![review.kind, review.item, id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for old in &others {
        delete(tx, old)?;
    }
    tx.execute(
        "UPDATE reviews SET state = 'waiting', card_json = ?2, base = ?3, stamp = ?4, reason = NULL, retry = 0, \
         blocked = 0, replaced = replaced OR ?5 WHERE id = ?1",
        params![id, card_json, base, stamp, !others.is_empty()],
    )?;
    Ok(others)
}

pub fn get(tx: &Transaction<'_>, id: &str) -> Result<Option<Review>, PolicyError> {
    let row = tx
        .query_row(
            &format!("SELECT {COLUMNS} FROM reviews WHERE id = ?1"),
            [id],
            read_row,
        )
        .optional()?;
    row.map(to_review).transpose()
}

/// Every review, oldest first.
pub fn all(tx: &Transaction<'_>) -> Result<Vec<Review>, PolicyError> {
    let rows = tx
        .prepare(&format!(
            "SELECT {COLUMNS} FROM reviews ORDER BY created_ms, id"
        ))?
        .query_map([], read_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(to_review).collect()
}

pub fn delete(tx: &Transaction<'_>, id: &str) -> Result<(), PolicyError> {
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
    tx.execute(
        "UPDATE reviews SET card_json = ?2, base = ?3 WHERE id = ?1 AND state = 'waiting'",
        params![id, card_json, base],
    )?;
    Ok(())
}

/// Moves a waiting review that can be applied to applying. `false`: it is not one (answered, replaced or withdrawn).
pub fn start_apply(tx: &Transaction<'_>, id: &str) -> Result<bool, PolicyError> {
    let n = tx.execute(
        "UPDATE reviews SET state = 'applying', reason = NULL, attempts = attempts + 1 WHERE id = ?1 AND state = 'waiting' AND blocked = 0",
        [id],
    )?;
    Ok(n == 1)
}

/// Marks waiting review `id` as one that cannot be applied, with why.
pub fn block(tx: &Transaction<'_>, id: &str, reason: &str) -> Result<(), PolicyError> {
    tx.execute(
        "UPDATE reviews SET reason = ?2, retry = 0, blocked = 1 WHERE id = ?1 AND state = 'waiting'",
        params![id, reason],
    )?;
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
    let newer = tx.execute(
        "UPDATE reviews SET replaced = 1 WHERE state = 'waiting' AND id <> ?1 \
         AND (kind, item) = (SELECT kind, item FROM reviews WHERE id = ?1)",
        [id],
    )?;
    if newer > 0 {
        delete(tx, id)?;
        return Ok(false);
    }
    tx.execute(
        "UPDATE reviews SET state = 'waiting', reason = ?2, retry = ?3, blocked = ?4 WHERE id = ?1",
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
    "id, kind, item, state, version, digest, card_json, base, stamp, reason, retry, blocked, replaced, conversation, \
     call_id, created_ms, attempts";

type Row = (Review, String);

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok((
        Review {
            id: r.get(0)?,
            kind: r.get(1)?,
            item: r.get(2)?,
            state: State::Preparing,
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
        },
        r.get(3)?,
    ))
}

fn to_review((mut review, state): Row) -> Result<Review, PolicyError> {
    review.state = State::parse(&state)?;
    Ok(review)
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
            assert!(!start_apply(tx, "a").unwrap(), "preparing");
            ready(tx, "a", "{}", "", "s").unwrap();
            assert!(start_apply(tx, "a").unwrap());
            assert!(!start_apply(tx, "a").unwrap(), "applying");
            assert!(!start_apply(tx, "gone").unwrap());
            assert!(fail(tx, "a", "no", false, true).unwrap());
            assert!(!start_apply(tx, "a").unwrap(), "blocked");
        });
    }

    #[test]
    fn a_failure_returns_to_waiting_with_its_reason_unless_a_newer_one_waits() {
        in_tx(|tx| {
            add(tx, "a", "x");
            ready(tx, "a", "{}", "", "s").unwrap();
            start_apply(tx, "a").unwrap();
            assert!(fail(tx, "a", "the disk is full", true, false).unwrap());
            let a = row(tx, "a");
            assert_eq!(
                (a.state, a.reason.as_deref(), a.retry, a.blocked),
                (State::Waiting, Some("the disk is full"), true, false)
            );
            // A second try clears the reason; a newer proposal arrives while it applies.
            start_apply(tx, "a").unwrap();
            assert_eq!(row(tx, "a").reason, None);
            add(tx, "b", "x");
            assert!(ready(tx, "b", "{}", "", "s").unwrap().is_empty());
            assert!(!fail(tx, "a", "no", true, false).unwrap());
            assert!(get(tx, "a").unwrap().is_none());
            assert!(row(tx, "b").replaced);
        });
    }
}
