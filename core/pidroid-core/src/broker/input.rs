//! What binds a tool call to the input its approval was asked for (architecture spec §7.3
//! "Approvals"). The runtime reports each call's canonical input at its gate and again as the
//! tool runs; Rust keeps the digest with the live call, stores it with every approval the call
//! files, and refuses a different one once the call was let run or the user answered. It checks
//! the integrity of values the runtime reports: it is no boundary against code in the runtime.

use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::Broker;
use crate::policy::PolicyError;

/// The SHA-256 of a call's canonical input.
pub(super) type InputDigest = [u8; 32];

/// What a live call is bound to.
#[derive(Debug, Clone, Copy)]
pub(super) struct BoundInput {
    digest: InputDigest,
    /// The call was let run with it.
    released: bool,
}

/// The digest of the canonical input `input`.
pub(super) fn digest(input: &str) -> InputDigest {
    Sha256::digest(input.as_bytes()).into()
}

/// What [`Broker::bind_input`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    /// The call is bound to this input. `cancelled`: it was bound to another while its cards
    /// were unanswered, and they were cancelled, so the call is asked about again.
    Ok { cancelled: bool },
    /// The call was let run, or allowed by the user, with another input.
    Changed,
    /// The user denied the call, asked about with another input.
    Denied,
}

impl Broker {
    /// The digest live call `task_id` is bound to.
    pub(super) fn input_digest(&self, task_id: &str) -> Option<InputDigest> {
        self.lock_leases().inputs.get(task_id).map(|b| b.digest)
    }

    /// The lease token of live call `task_id` when it is bound to `digest`: a check of it needs
    /// no database.
    pub(super) fn bound_lease(&self, task_id: &str, digest: InputDigest) -> Option<String> {
        let leases = self.lock_leases();
        let bound = leases.inputs.get(task_id)?;
        (bound.digest == digest)
            .then(|| leases.by_task.get(task_id).cloned())
            .flatten()
    }

    /// Records that call `task_id` was let run with the input it is bound to.
    pub(super) fn release_input(&self, task_id: &str) {
        if let Some(bound) = self.lock_leases().inputs.get_mut(task_id) {
            bound.released = true;
        }
    }

    /// Checks `input` against what call `task_id` is bound to (by this process, else by its
    /// newest approval), in `tx`, and binds the call to it. A call bound to nothing takes any
    /// input.
    pub(super) fn bind_input(
        &self,
        tx: &Connection,
        task_id: &str,
        input: Option<InputDigest>,
    ) -> Result<Binding, PolicyError> {
        let live = self.lock_leases().inputs.get(task_id).copied();
        let stored = match live {
            Some(bound) => Some(bound.digest),
            None => tx
                .query_row(
                    "SELECT input_digest FROM approvals \
                     WHERE task_id = ?1 AND input_digest IS NOT NULL ORDER BY rowid DESC LIMIT 1",
                    [task_id],
                    |r| r.get::<_, InputDigest>(0),
                )
                .optional()?,
        };
        let same = stored.is_none() || input == stored;
        let mut cancelled = false;
        if !same {
            if live.is_some_and(|b| b.released) || answered(tx, task_id, "allow")? {
                return Ok(Binding::Changed);
            }
            if answered(tx, task_id, "deny")? {
                return Ok(Binding::Denied);
            }
            cancelled = tx.execute(
                "UPDATE approvals SET answer = 'cancelled', answered_ms = ?2, delivered = 1 \
                 WHERE task_id = ?1 AND answer IS NULL",
                params![task_id, self.clock.now_ms() as i64],
            )? > 0;
        }
        let mut leases = self.lock_leases();
        match input {
            Some(digest) => {
                let released = same && live.is_some_and(|b| b.released);
                leases
                    .inputs
                    .insert(task_id.to_owned(), BoundInput { digest, released });
            }
            None => {
                leases.inputs.remove(task_id);
            }
        }
        Ok(Binding::Ok { cancelled })
    }
}

/// Whether an approval of call `task_id` was answered `answer`.
fn answered(tx: &Connection, task_id: &str, answer: &str) -> Result<bool, PolicyError> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM approvals WHERE task_id = ?1 AND answer = ?2)",
        [task_id, answer],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::broker::capability::Defaults;
    use crate::broker::{ApprovalAnswer, GateVerdict, GrantScope, Request, SystemClock};
    use crate::policy::PolicyStore;

    fn broker(dir: &std::path::Path) -> Arc<Broker> {
        let store = PolicyStore::open(&dir.join("policy.db")).unwrap();
        Broker::new(store, Defaults::default(), Arc::new(SystemClock))
    }

    /// One gate pass of task `t` reporting `input`; with `asks`, it declares a write of a file.
    fn gate(b: &Broker, input: &str, asks: bool) -> GateVerdict {
        let reqs: Vec<Request> = asks
            .then(|| Request::fs_contents(crate::broker::path::Verb::Write, "/files/a").unwrap())
            .into_iter()
            .collect();
        let input = (!input.is_empty()).then(|| digest(input));
        b.gate_with("t", None, None, "write", &reqs, None, &[], input, None)
            .unwrap()
    }

    fn pending(b: &Broker) -> Vec<String> {
        b.pending().unwrap().into_iter().map(|p| p.id.0).collect()
    }

    fn asked(b: &Broker, input: &str) -> String {
        match gate(b, input, true) {
            GateVerdict::Ask { approval_id } => approval_id.0,
            v => panic!("{v:?}"),
        }
    }

    fn answer(b: &Broker, id: &str, answer: ApprovalAnswer) {
        b.answer(&crate::broker::ApprovalId(id.into()), answer)
            .unwrap();
    }

    const ALLOW: ApprovalAnswer = ApprovalAnswer::Allow(GrantScope::Once);

    #[test]
    fn same_input_runs() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let id = asked(&b, "a");
        answer(&b, &id, ALLOW);
        let GateVerdict::Allow { lease } = gate(&b, "a", true) else {
            panic!("not run")
        };
        assert_eq!(gate(&b, "a", false), GateVerdict::Allow { lease });
    }

    #[test]
    fn a_changed_input_after_allow_is_denied() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let id = asked(&b, "a");
        answer(&b, &id, ALLOW);
        assert_eq!(gate(&b, "b", true), GateVerdict::Changed);
        assert_eq!(gate(&b, "", false), GateVerdict::Changed);
        assert!(pending(&b).is_empty());
    }

    #[test]
    fn a_changed_input_after_deny_is_not_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let id = asked(&b, "a");
        answer(&b, &id, ApprovalAnswer::Deny(GrantScope::Once));
        assert!(matches!(gate(&b, "b", true), GateVerdict::Deny { .. }));
        assert!(pending(&b).is_empty());
    }

    #[test]
    fn a_changed_input_while_pending_files_a_new_card_and_cancels_the_old() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let old = asked(&b, "a");
        let new = asked(&b, "b");
        assert_ne!(old, new);
        assert_eq!(pending(&b), [new]);
    }

    #[test]
    fn a_changed_input_after_a_run_verdict_is_denied() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        assert!(matches!(gate(&b, "a", false), GateVerdict::Allow { .. }));
        assert_eq!(gate(&b, "b", false), GateVerdict::Changed);
    }

    #[test]
    fn the_binding_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let id = asked(&b, "a");
        answer(&b, &id, ALLOW);
        drop(b);
        let b = broker(dir.path());
        assert_eq!(gate(&b, "b", false), GateVerdict::Changed);
        assert!(matches!(gate(&b, "a", true), GateVerdict::Allow { .. }));
    }

    /// A card a host call files while its tool runs carries the call's input too.
    #[test]
    fn a_card_filed_while_the_call_runs_stores_its_input() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let GateVerdict::Allow { lease } = gate(&b, "a", false) else {
            panic!("not run")
        };
        let call = b.lease_call(&lease).unwrap();
        let req = Request::fs_contents(crate::broker::path::Verb::Write, "/files/a").unwrap();
        b.policy
            .with_tx(|tx| {
                b.file_approval(tx, &call, &req, None, None, &Default::default())?;
                Ok(())
            })
            .unwrap();
        drop(b);
        let b = broker(dir.path());
        answer(&b, &pending(&b)[0], ALLOW);
        assert_eq!(gate(&b, "b", false), GateVerdict::Changed);
    }

    /// A call that filed no card, or one a release without the digest filed, is bound to
    /// nothing after a restart.
    #[test]
    fn a_task_with_no_stored_input_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let id = asked(&b, "");
        answer(&b, &id, ALLOW);
        drop(b);
        let b = broker(dir.path());
        assert!(matches!(gate(&b, "b", true), GateVerdict::Allow { .. }));
    }

    #[test]
    fn ending_a_task_forgets_its_input() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let id = asked(&b, "a");
        answer(&b, &id, ALLOW);
        assert!(matches!(gate(&b, "a", true), GateVerdict::Allow { .. }));
        b.cancel_task("t").unwrap();
        assert!(b.input_digest("t").is_none());
        // Its lease is over, so it is asked about again, whatever it now reports.
        asked(&b, "b");
    }
}
