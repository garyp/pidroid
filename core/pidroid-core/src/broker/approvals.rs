//! Approvals: the `beforeTool` gate, answers from the trusted channel, and their delivery
//! (spec §7.3 "Approvals").

use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

use super::capability::{card_description, CapabilityRequest, Mode, Params};
use super::grants::{insert_grant, request_from_json, request_json};
use super::{Broker, BrokerError, GrantScope, GrantSpec, Target};
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError};

/// At this many pending approvals, `gate` refuses instead of asking (Global Constraints).
const MAX_PENDING: i64 = 100;
/// `agent_says` is cut to this many characters.
const MAX_AGENT_SAYS: usize = 500;

/// `"apr_"` and the first 16 hex digits of `sha256(task_id ‖ request JSON ‖ attempt)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ApprovalId(pub String);

/// An approval waiting for the user, with what the trusted card shows.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingApproval {
    pub id: ApprovalId,
    pub task_id: String,
    pub tool: String,
    pub request: CapabilityRequest,
    /// Generated from the capability schema (Rust-owned text).
    pub description: String,
    /// The agent's explanation, shown marked "the agent says".
    pub agent_says: Option<String>,
    pub created_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Allow(GrantScope),
    Deny(GrantScope),
}

/// An answer, for delivery to the parked task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub id: ApprovalId,
    pub task_id: String,
    pub allow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateVerdict {
    Allow,
    Deny {
        capability: String,
    },
    /// Park on this approval.
    Ask {
        approval_id: ApprovalId,
    },
    /// Fail with `CapabilityRequired`; never park (nested calls, the pending cap).
    Required {
        capability: String,
    },
}

fn approval_id(task_id: &str, request_json: &str, attempt: i64) -> ApprovalId {
    // JSON-encoded, so no choice of task id can collide with another (task, request) pair.
    let input = serde_json::to_string(&(task_id, request_json, attempt)).expect("serializes");
    let digest = Sha256::digest(input.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    ApprovalId(format!("apr_{hex}"))
}

/// What a gate decided inside its transaction; side effects that take the store's lock
/// (audit, notices) happen after it commits.
enum Outcome {
    Verdict(GateVerdict),
    Refused {
        capability: String,
        denied: bool,
    },
    Asked {
        first: ApprovalId,
        created: Vec<(ApprovalId, String)>,
    },
}

impl Broker {
    /// The `beforeTool` gate for one tool call declaring `reqs`.
    ///
    /// - `Allow` when every request is allowed now.
    /// - `Deny` when one is denied, by a grant, a default or a deny answer to this task's
    ///   approval (nested or not). It is audited and noticed like an `authorize` refusal.
    /// - With `nested`, the first request that asks gives `Required` and a notice; no
    ///   approval is created.
    /// - Otherwise each request that asks gets an approval (idempotent per task, request and
    ///   attempt), and the first is returned to park on. An approval answered allow whose
    ///   grant no longer covers the request is followed by a new attempt.
    /// - At [`MAX_PENDING`] pending approvals, `Required` and a notice instead.
    pub fn gate(
        &self,
        task_id: &str,
        tool: &str,
        reqs: &[CapabilityRequest],
        agent_says: Option<String>,
        nested: bool,
    ) -> Result<GateVerdict, PolicyError> {
        let agent_says = agent_says.map(|s| s.chars().take(MAX_AGENT_SAYS).collect::<String>());
        let now = self.clock.now_ms();
        let outcome = self.policy.with_tx(|tx| {
            // (request JSON, capability, existing pending approval or the attempt to create)
            let mut plans: Vec<(String, String, Result<ApprovalId, i64>)> = Vec::new();
            for req in reqs {
                let capability = req.capability().to_string();
                let denied = Outcome::Refused {
                    capability: capability.clone(),
                    denied: true,
                };
                match self.evaluate(tx, req)?.0 {
                    Mode::Allow => continue,
                    Mode::Deny => return Ok(denied),
                    Mode::Ask => {}
                }
                let rj = request_json(req);
                let newest: Option<(String, i64, Option<String>)> = tx
                    .query_row(
                        "SELECT id, attempt, answer FROM approvals \
                         WHERE task_id = ?1 AND request_json = ?2 \
                         ORDER BY attempt DESC LIMIT 1",
                        params![task_id, rj],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                // A deny answer to this task's approval holds for nested calls too.
                if matches!(&newest, Some((_, _, Some(a))) if a == "deny") {
                    return Ok(denied);
                }
                if nested {
                    return Ok(Outcome::Refused {
                        capability,
                        denied: false,
                    });
                }
                let plan = match newest {
                    None => Err(0),
                    Some((id, _, None)) => Ok(ApprovalId(id)),
                    Some((_, attempt, Some(_))) => Err(attempt + 1),
                };
                plans.push((rj, capability, plan));
            }
            let Some(first_cap) = plans.first().map(|p| p.1.clone()) else {
                return Ok(Outcome::Verdict(GateVerdict::Allow));
            };
            let new = plans.iter().filter(|p| p.2.is_err()).count() as i64;
            let pending: i64 = tx.query_row(
                "SELECT COUNT(*) FROM approvals WHERE answer IS NULL",
                [],
                |r| r.get(0),
            )?;
            if new > 0 && pending + new > MAX_PENDING {
                return Ok(Outcome::Refused {
                    capability: first_cap,
                    denied: false,
                });
            }
            let mut ids = Vec::new();
            let mut created = Vec::new();
            for (rj, capability, plan) in plans {
                let id = match plan {
                    Ok(id) => id,
                    Err(attempt) => {
                        let id = approval_id(task_id, &rj, attempt);
                        tx.execute(
                            "INSERT INTO approvals(id, task_id, tool, request_json, attempt, \
                             created_ms, agent_says) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![id.0, task_id, tool, rj, attempt, now as i64, agent_says],
                        )?;
                        created.push((id.clone(), capability));
                        id
                    }
                };
                ids.push(id);
            }
            Ok(Outcome::Asked {
                first: ids.swap_remove(0),
                created,
            })
        })?;
        Ok(match outcome {
            Outcome::Verdict(v) => v,
            Outcome::Refused { capability, denied } => {
                self.refused(&capability, denied, None);
                if denied {
                    GateVerdict::Deny { capability }
                } else {
                    GateVerdict::Required { capability }
                }
            }
            Outcome::Asked { first, created } => {
                for (id, capability) in created {
                    self.policy.record(AuditEvent {
                        ext: None,
                        kind: AuditKind::ApprovalRequested {
                            id: id.0,
                            capability,
                        },
                    });
                }
                GateVerdict::Ask { approval_id: first }
            }
        })
    }

    /// Records the user's answer. An allow, or a deny scoped `1h` or `always`, mints a grant
    /// for exactly the card's parameters (the whole capability when it has none). A deny
    /// scoped `once` mints nothing; the gate denies that task and request from then on.
    pub fn answer(&self, id: &ApprovalId, answer: ApprovalAnswer) -> Result<Answered, BrokerError> {
        let now = self.clock.now_ms();
        let (allow, scope) = match answer {
            ApprovalAnswer::Allow(s) => (true, s),
            ApprovalAnswer::Deny(s) => (false, s),
        };
        let decision = if allow { "allow" } else { "deny" };
        let answered = self.policy.with_tx(|tx| {
            let row: Option<(String, String, Option<String>)> = tx
                .query_row(
                    "SELECT task_id, request_json, answer FROM approvals WHERE id = ?1",
                    [&id.0],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((task_id, rj, previous)) = row else {
                return Ok(Err(BrokerError::UnknownApproval(id.0.clone())));
            };
            if previous.is_some() {
                return Ok(Err(BrokerError::AlreadyAnswered(id.0.clone())));
            }
            tx.execute(
                "UPDATE approvals SET answer = ?2, scope = ?3, answered_ms = ?4 WHERE id = ?1",
                params![id.0, decision, scope.as_str(), now as i64],
            )?;
            if allow || scope != GrantScope::Once {
                let (capability, params) = request_from_json(&rj)?.into_parts();
                let target = match params {
                    Params::None => Target::Any,
                    p => Target::Exact(p),
                };
                let spec = GrantSpec {
                    capability,
                    target,
                    mode: if allow { Mode::Allow } else { Mode::Deny },
                    scope,
                };
                insert_grant(tx, &spec, now, Some(id))?;
            }
            Ok(Ok(Answered {
                id: id.clone(),
                task_id,
                allow,
            }))
        })??;
        self.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::ApprovalAnswered {
                id: id.0.clone(),
                decision: decision.into(),
                scope: scope.as_str().into(),
            },
        });
        Ok(answered)
    }

    /// Unanswered approvals, oldest first.
    pub fn pending(&self) -> Result<Vec<PendingApproval>, PolicyError> {
        self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT id, task_id, tool, request_json, agent_says, created_ms FROM approvals \
                 WHERE answer IS NULL ORDER BY created_ms, rowid",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })?;
            rows.map(|row| {
                let (id, task_id, tool, rj, agent_says, created) = row?;
                let request = request_from_json(&rj)?;
                Ok(PendingApproval {
                    id: ApprovalId(id),
                    task_id,
                    tool,
                    description: card_description(&request),
                    request,
                    agent_says,
                    created_ms: created as u64,
                })
            })
            .collect()
        })
    }

    /// Answers not yet delivered to their task, oldest first.
    pub fn undelivered(&self) -> Result<Vec<Answered>, PolicyError> {
        self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT id, task_id, answer FROM approvals \
                 WHERE answer IS NOT NULL AND delivered = 0 ORDER BY answered_ms, rowid",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(Answered {
                    id: ApprovalId(r.get(0)?),
                    task_id: r.get(1)?,
                    allow: r.get::<_, String>(2)? == "allow",
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Marks an answer delivered. An unknown or unanswered approval is refused.
    pub fn mark_delivered(&self, id: &ApprovalId) -> Result<(), BrokerError> {
        self.policy.with_tx(|tx| {
            let answer: Option<Option<String>> = tx
                .query_row("SELECT answer FROM approvals WHERE id = ?1", [&id.0], |r| {
                    r.get(0)
                })
                .optional()?;
            Ok(match answer {
                None => Err(BrokerError::UnknownApproval(id.0.clone())),
                Some(None) => Err(BrokerError::Unanswered(id.0.clone())),
                Some(Some(_)) => {
                    tx.execute("UPDATE approvals SET delivered = 1 WHERE id = ?1", [&id.0])?;
                    Ok(())
                }
            })
        })?
    }
}

/// The trusted UI→core approval channel. Offline, it records answers; Task 13a adds
/// delivery to a running runtime.
#[derive(Clone)]
pub struct ApprovalChannel {
    broker: Arc<Broker>,
}

impl ApprovalChannel {
    pub fn offline(broker: Arc<Broker>) -> Self {
        Self { broker }
    }

    pub fn pending(&self) -> Result<Vec<PendingApproval>, PolicyError> {
        self.broker.pending()
    }

    pub async fn answer(&self, id: &ApprovalId, a: ApprovalAnswer) -> Result<(), BrokerError> {
        self.broker.answer(id, a).map(|_| ())
    }
}
