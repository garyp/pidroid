//! What waits for the user (waiting-on-you design, section 3): the `asks` table, one row for each approval, dialog and
//! review from when it is asked until its answer was carried out. Whether something waits, or was answered and is still
//! to be carried out, is only here; what it is about stays in its kind's own tables (`approvals`, `ext_runs`,
//! `reviews`), which may read this one in a join. Only this module writes SQL for it.
//!
//! An event becomes row changes in [`decide`], which touches no database, and [`apply`] makes them in the caller's
//! transaction, so an ask changes in the same commit as its kind's rows. A task that ends takes its asks with it
//! ([`end_task`]): one fixed statement, whatever their kind and state.
//!
//! An ask is named by its kind and id together. A dialog's id starts with a task id that the untrusted runtime
//! reports, so an id alone could be made to collide with an approval's or a review's.

#[cfg(test)]
use rusqlite::OptionalExtension;
use rusqlite::{params, Transaction};

use crate::policy::PolicyError;

/// What asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The app, for the broker (`approvals.id`).
    Approval,
    /// An extension's code ([`dialog_id`]).
    Dialog,
    /// The app, for a proposed change (`reviews.id`).
    Review,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Approval => "approval",
            Kind::Dialog => "dialog",
            Kind::Review => "review",
        }
    }
}

/// How far an ask is. One that was carried out, or ended otherwise, has no row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// Shown, or a dialog queued behind another.
    Waiting,
    /// The user's answer is stored and still to be carried out.
    Answered,
}

impl State {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Answered => "answered",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self, PolicyError> {
        Ok(match s {
            "waiting" => State::Waiting,
            "answered" => State::Answered,
            other => {
                return Err(PolicyError::Corrupt(format!(
                    "ask state {other:?} is not one"
                )))
            }
        })
    }
}

/// What [`decide`] knows of a stored ask.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ask {
    seq: i64,
    id: String,
    state: State,
    task: Option<String>,
    conversation: Option<String>,
}

/// Something that starts to wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct New<'a> {
    pub kind: Kind,
    pub id: &'a str,
    /// The call or run that asks; `None` for a review.
    pub task: Option<&'a str>,
    pub conversation: Option<&'a str>,
    pub created_ms: Option<i64>,
    /// A dialog's surface, JSON.
    pub surface: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Event<'a> {
    /// It is shown. One that waits and is shown again keeps its place and time.
    Asked(New<'a>),
    /// The user answered. `answer` is a dialog's, JSON (`null`: dismissed); the other kinds keep theirs.
    Answered {
        kind: Kind,
        id: &'a str,
        answer: Option<&'a str>,
    },
    /// The answer could not be carried out: it waits again.
    Reopened { kind: Kind, id: &'a str },
    /// It was carried out, or there is nothing left to ask.
    Ended { kind: Kind, id: &'a str },
}

impl Event<'_> {
    fn kind(&self) -> Kind {
        match self {
            Event::Asked(new) => new.kind,
            Event::Answered { kind, .. }
            | Event::Reopened { kind, .. }
            | Event::Ended { kind, .. } => *kind,
        }
    }
}

/// One change of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change<'a> {
    Insert(New<'a>),
    /// Another surface for the dialog that waits.
    Show {
        seq: i64,
        surface: Option<&'a str>,
    },
    Move {
        seq: i64,
        to: State,
        answer: Option<&'a str>,
    },
    Delete {
        seq: i64,
    },
}

/// Why an answer is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Nothing of this kind and id waits.
    Gone,
    AlreadyAnswered,
    /// A dialog queued behind another.
    NotShown,
}

/// What `event` changes among `rows`, the stored asks of its kind in the order of asking.
fn decide<'a>(rows: &[Ask], event: &Event<'a>) -> Result<Vec<Change<'a>>, Refusal> {
    let find = |id: &str| rows.iter().find(|r| r.id == id);
    Ok(match *event {
        Event::Asked(new) => match find(new.id) {
            Some(row) if row.state == State::Waiting && new.surface.is_some() => {
                vec![Change::Show {
                    seq: row.seq,
                    surface: new.surface,
                }]
            }
            // The answer is to the surface the user saw.
            Some(_) => vec![],
            None => {
                // A run waits on one dialog at a time: its next one takes the place of one it no longer waits on. One
                // that was answered stays until its answer was delivered, which the run may show its next one before.
                let mut out: Vec<Change<'a>> = rows
                    .iter()
                    .filter(|r| {
                        new.kind == Kind::Dialog
                            && r.state == State::Waiting
                            && r.task.as_deref() == new.task
                    })
                    .map(|r| Change::Delete { seq: r.seq })
                    .collect();
                out.push(Change::Insert(new));
                out
            }
        },
        Event::Answered { kind, id, answer } => {
            let row = find(id).ok_or(Refusal::Gone)?;
            if row.state == State::Answered {
                return Err(Refusal::AlreadyAnswered);
            }
            let first = rows
                .iter()
                .find(|r| r.state == State::Waiting && r.conversation == row.conversation);
            if kind == Kind::Dialog && first.is_some_and(|f| f.seq != row.seq) {
                return Err(Refusal::NotShown);
            }
            vec![Change::Move {
                seq: row.seq,
                to: State::Answered,
                answer,
            }]
        }
        Event::Reopened { id, .. } => find(id)
            .filter(|r| r.state == State::Answered)
            .map(|r| Change::Move {
                seq: r.seq,
                to: State::Waiting,
                answer: None,
            })
            .into_iter()
            .collect(),
        Event::Ended { id, .. } => find(id)
            .map(|r| Change::Delete { seq: r.seq })
            .into_iter()
            .collect(),
    })
}

/// Makes the changes of `event` in `tx` and returns them; the inner error: the answer is refused and nothing changed.
pub(crate) fn apply<'a>(
    tx: &Transaction<'_>,
    event: &Event<'a>,
) -> Result<Result<Vec<Change<'a>>, Refusal>, PolicyError> {
    let changes = match decide(&rows_of(tx, event.kind())?, event) {
        Ok(changes) => changes,
        Err(refused) => return Ok(Err(refused)),
    };
    for change in &changes {
        match *change {
            Change::Insert(new) => tx.execute(
                "INSERT INTO asks(id, kind, state, task_id, conversation, created_ms, surface_json) \
                 VALUES (?1, ?2, 'waiting', ?3, ?4, ?5, ?6)",
                params![
                    new.id,
                    new.kind.as_str(),
                    new.task,
                    new.conversation,
                    new.created_ms,
                    new.surface
                ],
            )?,
            Change::Show { seq, surface } => tx.execute(
                "UPDATE asks SET surface_json = ?2 WHERE seq = ?1",
                params![seq, surface],
            )?,
            Change::Move { seq, to, answer } => tx.execute(
                "UPDATE asks SET state = ?2, answer_json = ?3 WHERE seq = ?1",
                params![seq, to.as_str(), answer],
            )?,
            Change::Delete { seq } => tx.execute("DELETE FROM asks WHERE seq = ?1", [seq])?,
        };
    }
    Ok(Ok(changes))
}

/// [`apply`] for an event that is never refused; whether anything changed.
fn change(tx: &Transaction<'_>, event: &Event<'_>) -> Result<bool, PolicyError> {
    Ok(apply(tx, event)?.is_ok_and(|changes| !changes.is_empty()))
}

/// [`Event::Asked`].
pub(crate) fn asked(tx: &Transaction<'_>, new: New<'_>) -> Result<(), PolicyError> {
    change(tx, &Event::Asked(new)).map(drop)
}

/// [`Event::Answered`].
pub(crate) fn answered(
    tx: &Transaction<'_>,
    kind: Kind,
    id: &str,
    answer: Option<&str>,
) -> Result<Result<(), Refusal>, PolicyError> {
    Ok(apply(tx, &Event::Answered { kind, id, answer })?.map(drop))
}

/// [`Event::Reopened`]; `false`: it was not answered.
pub(crate) fn reopened(tx: &Transaction<'_>, kind: Kind, id: &str) -> Result<bool, PolicyError> {
    change(tx, &Event::Reopened { kind, id })
}

/// [`Event::Ended`]; `false`: there was none.
pub(crate) fn ended(tx: &Transaction<'_>, kind: Kind, id: &str) -> Result<bool, PolicyError> {
    change(tx, &Event::Ended { kind, id })
}

/// Ends every ask of task `task`, which ended, was stopped or lost its extension; how many went. No kind's logic is in
/// it, and nothing is decided: a task that is gone asks nothing. The sweep at start calls it for each stored task that
/// the runtime does not have.
pub(crate) fn end_task(tx: &Transaction<'_>, task: &str) -> Result<usize, PolicyError> {
    Ok(tx.execute("DELETE FROM asks WHERE task_id = ?1", [task])?)
}

/// The state of ask `id` of `kind`, if it has a row.
#[cfg(test)]
pub(crate) fn state(
    tx: &Transaction<'_>,
    kind: Kind,
    id: &str,
) -> Result<Option<State>, PolicyError> {
    tx.query_row(
        "SELECT state FROM asks WHERE kind = ?1 AND id = ?2",
        [kind.as_str(), id],
        |r| r.get::<_, String>(0),
    )
    .optional()?
    .map(|s| State::parse(&s))
    .transpose()
}

/// The asks of `kind`, in the order of asking.
fn rows_of(tx: &Transaction<'_>, kind: Kind) -> Result<Vec<Ask>, PolicyError> {
    let mut stmt = tx.prepare_cached(
        "SELECT seq, id, state, task_id, conversation FROM asks WHERE kind = ?1 ORDER BY seq",
    )?;
    let rows = stmt.query_map([kind.as_str()], |r| {
        Ok((
            Ask {
                seq: r.get(0)?,
                id: r.get(1)?,
                state: State::Waiting,
                task: r.get(3)?,
                conversation: r.get(4)?,
            },
            r.get::<_, String>(2)?,
        ))
    })?;
    rows.map(|row| {
        let (mut ask, state) = row?;
        ask.state = State::parse(&state)?;
        Ok(ask)
    })
    .collect()
}

/// Removes what dialogs showed and what the user answered from a `policy.db` snapshot, leaving none of it in free
/// pages: a typed answer can be a secret, and a restore takes no ask that a backup holds.
pub(crate) fn leave_out(db: &std::path::Path) -> rusqlite::Result<()> {
    let c = rusqlite::Connection::open(db)?;
    c.execute_batch(
        "PRAGMA secure_delete = ON; UPDATE asks SET surface_json = NULL, answer_json = NULL; VACUUM;",
    )?;
    c.close().map_err(|(_, e)| e)
}

/// Whether `task` is a task of the runtime, which its asks' answers are delivered to. The approval of a link the user
/// tapped names the app's own caller instead ([`crate::app::App::open_link`]).
pub(crate) fn has_task(task: &str) -> bool {
    !task.starts_with(crate::app::UI_OPEN_PREFIX)
}

/// The id of dialog `n` of task `task`.
pub(crate) fn dialog_id(task: &str, n: u32) -> String {
    format!("{task}:{n}")
}

/// The task and number of dialog `id`, as [`dialog_id`] wrote it.
pub(crate) fn parse_dialog_id(id: &str) -> Option<(&str, u32)> {
    let (task, n) = id.rsplit_once(':')?;
    let parsed: u32 = n.parse().ok()?;
    (parsed > 0 && parsed.to_string() == n && !task.is_empty()).then_some((task, parsed))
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

    fn dialog<'a>(id: &'a str, conversation: &'a str, surface: &'a str) -> New<'a> {
        New {
            kind: Kind::Dialog,
            id,
            task: Some(parse_dialog_id(id).unwrap().0),
            conversation: Some(conversation),
            created_ms: Some(1),
            surface: Some(surface),
        }
    }

    fn plain(kind: Kind, id: &str) -> New<'_> {
        New {
            kind,
            id,
            task: (kind == Kind::Approval).then_some("7"),
            conversation: None,
            created_ms: Some(1),
            surface: None,
        }
    }

    /// Every ask as `kind id state surface answer`, in order.
    fn rows(tx: &Transaction<'_>) -> Vec<String> {
        tx.prepare(
            "SELECT concat_ws(' ', kind, id, state, ifnull(surface_json, '-'), ifnull(answer_json, '-')) \
             FROM asks ORDER BY seq",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    #[test]
    fn every_kind_goes_from_waiting_to_answered_to_gone_or_back() {
        for kind in [Kind::Approval, Kind::Dialog, Kind::Review] {
            in_tx(|tx| {
                let id = "7:1";
                let answer = |a| answered(tx, kind, id, a).unwrap();
                // No row.
                assert_eq!(answer(None), Err(Refusal::Gone));
                assert!(!reopened(tx, kind, id).unwrap());
                assert!(!ended(tx, kind, id).unwrap());
                assert_eq!(state(tx, kind, id).unwrap(), None);
                // Waiting.
                asked(tx, plain(kind, id)).unwrap();
                assert_eq!(state(tx, kind, id).unwrap(), Some(State::Waiting));
                asked(tx, plain(kind, id)).unwrap();
                assert_eq!(rows(tx).len(), 1);
                assert!(!reopened(tx, kind, id).unwrap());
                assert_eq!(answer(Some("1")), Ok(()));
                // Answered.
                assert_eq!(rows(tx), [format!("{} 7:1 answered - 1", kind.as_str())]);
                assert_eq!(answer(Some("2")), Err(Refusal::AlreadyAnswered));
                asked(tx, plain(kind, id)).unwrap();
                assert_eq!(rows(tx), [format!("{} 7:1 answered - 1", kind.as_str())]);
                assert!(reopened(tx, kind, id).unwrap());
                assert_eq!(rows(tx), [format!("{} 7:1 waiting - -", kind.as_str())]);
                // Ended from either state.
                assert!(ended(tx, kind, id).unwrap());
                asked(tx, plain(kind, id)).unwrap();
                assert_eq!(answer(None), Ok(()));
                assert!(ended(tx, kind, id).unwrap());
                assert_eq!(rows(tx), [""; 0]);
            });
        }
    }

    /// An answer names the kind it is for, and another kind's ask of the same id is not touched.
    #[test]
    fn an_id_is_one_kind_s() {
        in_tx(|tx| {
            asked(tx, plain(Kind::Approval, "7:1")).unwrap();
            assert_eq!(
                answered(tx, Kind::Dialog, "7:1", None).unwrap(),
                Err(Refusal::Gone)
            );
            asked(tx, dialog("7:1", "2", "s")).unwrap();
            asked(tx, plain(Kind::Review, "7:1")).unwrap();
            assert!(ended(tx, Kind::Review, "7:1").unwrap());
            assert_eq!(answered(tx, Kind::Dialog, "7:1", None).unwrap(), Ok(()));
            assert_eq!(
                rows(tx),
                ["approval 7:1 waiting - -", "dialog 7:1 answered s -"]
            );
        });
    }

    #[test]
    fn a_conversation_s_dialogs_are_answered_in_the_order_of_asking() {
        in_tx(|tx| {
            asked(tx, dialog("7:1", "2", "a")).unwrap();
            asked(tx, dialog("8:1", "2", "b")).unwrap();
            asked(tx, dialog("9:1", "3", "c")).unwrap();
            let answer = |id| answered(tx, Kind::Dialog, id, Some("null")).unwrap();
            assert_eq!(answer("8:1"), Err(Refusal::NotShown));
            assert_eq!(answer("9:1"), Ok(()));
            // Shown again, it keeps its place.
            asked(tx, dialog("7:1", "2", "a2")).unwrap();
            assert_eq!(answer("8:1"), Err(Refusal::NotShown));
            assert_eq!(answer("7:1"), Ok(()));
            // The one behind it shows while the answer is delivered, and gives way again if that failed.
            assert_eq!(answer("8:1"), Ok(()));
            assert!(reopened(tx, Kind::Dialog, "8:1").unwrap());
            assert!(reopened(tx, Kind::Dialog, "7:1").unwrap());
            assert_eq!(answer("8:1"), Err(Refusal::NotShown));
            assert_eq!(
                rows(tx),
                [
                    "dialog 7:1 waiting a2 -",
                    "dialog 8:1 waiting b -",
                    "dialog 9:1 answered c null"
                ]
            );
        });
    }

    #[test]
    fn a_run_waits_on_one_dialog() {
        in_tx(|tx| {
            asked(tx, dialog("7:1", "2", "a")).unwrap();
            asked(tx, dialog("8:1", "2", "b")).unwrap();
            assert_eq!(
                answered(tx, Kind::Dialog, "7:1", Some("1")).unwrap(),
                Ok(())
            );
            // The answered one stays until it was delivered; the next one queues behind the others.
            asked(tx, dialog("7:2", "2", "c")).unwrap();
            asked(tx, dialog("7:3", "2", "d")).unwrap();
            assert_eq!(
                rows(tx),
                [
                    "dialog 7:1 answered a 1",
                    "dialog 8:1 waiting b -",
                    "dialog 7:3 waiting d -"
                ]
            );
        });
    }

    #[test]
    fn a_task_takes_all_its_asks_with_it() {
        in_tx(|tx| {
            asked(tx, plain(Kind::Approval, "a")).unwrap();
            asked(tx, plain(Kind::Approval, "b")).unwrap();
            asked(tx, dialog("7:1", "2", "s")).unwrap();
            asked(tx, dialog("70:1", "2", "s")).unwrap();
            asked(tx, plain(Kind::Review, "r")).unwrap();
            assert_eq!(answered(tx, Kind::Approval, "b", None).unwrap(), Ok(()));
            assert_eq!(end_task(tx, "7").unwrap(), 3);
            assert_eq!(end_task(tx, "7").unwrap(), 0);
            assert_eq!(
                rows(tx),
                ["dialog 70:1 waiting s -", "review r waiting - -"]
            );
        });
    }

    #[test]
    fn dialog_ids_are_read_as_they_are_written() {
        assert_eq!(parse_dialog_id(&dialog_id("7", 2)), Some(("7", 2)));
        for bad in [
            "",
            "7",
            "7:",
            ":1",
            "7:0",
            "7:01",
            "7:+1",
            "7:-1",
            "7:x",
            "7:4294967296",
        ] {
            assert_eq!(parse_dialog_id(bad), None, "{bad}");
        }
    }
}
