//! Approvals: the `beforeTool` gate, answers from the trusted channel, and their delivery
//! (spec §7.3 "Approvals").

use std::sync::Arc;

use futures::future::BoxFuture;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::capability::{
    card_description, card_unsafe, Capability, CapabilityRequest, DeviceOp, Mode, Params,
};
use super::grants::{insert_grant, request_from_json, request_json, Leases};
use super::{wire, Broker, BrokerError, GrantScope, GrantSpec, HopPin, Target, LEASE_MS};
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError};
use crate::runtime::{json_host_fn, HostFn, HostTable};

/// At this many pending approvals, `gate` refuses instead of asking (Global Constraints).
const MAX_PENDING: i64 = 100;
/// `agent_says` is cut to this many characters.
const MAX_AGENT_SAYS: usize = 500;
/// The tool name on an approval card is cut to this many characters.
const MAX_TOOL_NAME: usize = 64;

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
    /// Generated from the capability schema (Rust-owned text). A hop pinned to a device on the
    /// local network, `local_network` or not, starts with the sentence that says so.
    pub description: String,
    /// The agent's explanation, shown marked "the agent says".
    pub agent_says: Option<String>,
    pub created_ms: u64,
    /// Whether `Allow(Once)` is an answer this card takes (false for [`REQUEST_GRANT`]); a UI
    /// hides the option when it is not.
    pub once_allowed: bool,
    /// Whether [`ApprovalAnswer::AllowSite`] is an answer this card takes: the request is a
    /// page request (`net` with [`Params::Net`], method `GET`) and not `local_network`.
    pub site_allowed: bool,
    /// A redirect hop to a device on the user's local network (a private, loopback or
    /// link-local address, from another origin; see [`Broker::pin_hop`]): the card takes only
    /// `Allow(Once)` and `Deny(Once)`, and its description says where the hop goes.
    pub local_network: bool,
}

/// The built-in tool with which the agent asks for a capability. Its call does nothing but
/// ask, so a lease on it (`Allow(Once)`, ruling O9) would end unused with that call:
/// [`Broker::answer`] refuses it.
pub const REQUEST_GRANT: &str = "request_grant";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Allow(GrantScope),
    /// Allow a page request (`net` with [`Params::Net`], method `GET`) for its whole origin:
    /// mints `net:<origin>` with [`Target::Any`] in `scope` (`Once`: a lease on the call).
    /// Refused ([`BrokerError::InvalidGrant`]) for any other request; `Once` on a
    /// [`REQUEST_GRANT`] card is [`BrokerError::OnceNotAllowed`], as for `Allow`.
    AllowSite(GrantScope),
    Deny(GrantScope),
}

/// An answer, for delivery to the parked task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub id: ApprovalId,
    pub task_id: String,
    pub allow: bool,
}

/// What decided a gate's `Deny`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// The capability's default (or a request that does not validate), with no grant.
    Default,
    /// A deny grant.
    Grant,
    /// The user answered this task's newest approval for the request with deny.
    Answer,
}

impl DenyReason {
    /// `"default"`, `"grant"` or `"answer"`, as `broker_check` reports it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Grant => "grant",
            Self::Answer => "answer",
        }
    }
}

/// Whether `req` is a page request, which "Allow this site" can grant for its origin. Only a
/// `GET`: a site grant covers every method, so a card for another method never offers it.
fn site_allowed(req: &CapabilityRequest) -> bool {
    matches!(req.params(), Params::Net { method, .. } if method == "GET")
}

/// The host of a `net` request's URL, for a local-network card.
fn local_host(req: &CapabilityRequest) -> Option<String> {
    let Params::Net { url, .. } = req.params() else {
        return None;
    };
    Some(url::Url::parse(url).ok()?.host_str()?.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateVerdict {
    /// The call runs. `lease` is the token naming this tool call in its host calls (`call`):
    /// [`Broker::authorize`] resolves it to the task with [`Broker::lease_task`], so only code
    /// holding the token can use the call's leases. One token per task, until
    /// [`Broker::cancel_task`].
    Allow { lease: String },
    Deny {
        capability: String,
        reason: DenyReason,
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

/// A request of a gate that asks: the request, its JSON, its capability, a pinned hop's pin,
/// and its pending approval or the attempt to create.
type Plan<'a> = (
    &'a CapabilityRequest,
    String,
    String,
    Option<super::HopAddr>,
    Result<ApprovalId, i64>,
);

/// What a gate decided inside its transaction; side effects that take the store's lock
/// (audit, notices) happen after it commits.
enum Outcome {
    /// Every request is allowed: the call runs.
    Runs,
    /// `denied` is `Some(reason)` for a `Deny`, `None` for `Required`.
    Refused {
        request: CapabilityRequest,
        denied: Option<DenyReason>,
    },
    Asked {
        first: ApprovalId,
        created: Vec<(ApprovalId, String)>,
    },
}

impl Broker {
    /// The `beforeTool` gate for one tool call declaring `reqs`.
    ///
    /// - `Allow` when every request is allowed now, counting this task's leases (ruling O9),
    ///   whose [`LEASE_MS`] start then: the tool call runs, named by the returned lease token.
    /// - `Deny` when one is denied, by a grant, a default or a deny answer to this task's
    ///   approval (nested or not), with the [`DenyReason`]. It is audited like an `authorize`
    ///   refusal.
    /// - With `nested`, the first request that asks gives `Required`; no approval is created.
    /// - Otherwise each request that asks gets an approval (idempotent per task, request and
    ///   attempt), and the first is returned to park on. An approval answered allow whose
    ///   grant no longer covers the request is followed by a new attempt.
    /// - At [`MAX_PENDING`] pending approvals, `Required` instead.
    /// - A redirect hop egress pinned as local ([`Broker::pin_hop`]) is
    ///   allowed only by this task's local-network approval for it, answered `Allow(Once)`,
    ///   while its lease lives: no other grant or lease covers it, so it asks on a card marked
    ///   `local_network` (a deny still wins). The approval stores the pinned address (also of
    ///   a same-origin hop inside a pinned device, which otherwise follows the normal rules),
    ///   so after a restart the hop is still pinned; one with no valid stored address is
    ///   denied.
    ///
    /// The gate never adds an Inbox notice: every refusal goes back to the call.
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
            // (request, its JSON, capability, local network, existing pending approval or the
            // attempt to create)
            let mut plans: Vec<Plan<'_>> = Vec::new();
            for req in reqs {
                let capability = req.capability().to_string();
                let denied = |reason| Outcome::Refused {
                    request: req.clone(),
                    denied: Some(reason),
                };
                // A local hop (pinned in memory, or on this task's approval after a restart)
                // counts no grant or lease but its own card's (below), so a deny answer to
                // its card is found before any grant could allow it.
                // A same-origin hop inside a pinned device keeps its pin but follows the
                // normal rules.
                let pin = match self.hop_pin(tx, task_id, req)? {
                    HopPin::Public => None,
                    HopPin::Pinned(pin) => Some(pin),
                    HopPin::Unpinned => return Ok(denied(DenyReason::Default)),
                };
                let local = pin.is_some_and(|p| p.local);
                let leases = if local {
                    Leases::None
                } else {
                    Leases::OfCall(task_id)
                };
                match self.evaluate(tx, req, leases)? {
                    (Mode::Allow, _) if !local => continue,
                    (Mode::Deny, None) => return Ok(denied(DenyReason::Default)),
                    (Mode::Deny, Some(_)) => return Ok(denied(DenyReason::Grant)),
                    _ => {}
                }
                let rj = request_json(req);
                let newest: Option<(String, i64, Option<String>, bool)> = tx
                    .query_row(
                        "SELECT id, attempt, answer, local_network FROM approvals \
                         WHERE task_id = ?1 AND request_json = ?2 \
                         ORDER BY attempt DESC LIMIT 1",
                        params![task_id, rj],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                // A deny answer to this task's approval holds for nested calls too.
                if matches!(&newest, Some((_, _, Some(a), _)) if a == "deny") {
                    return Ok(denied(DenyReason::Answer));
                }
                // A local hop runs on its own card's `Allow(Once)` while that lease lives.
                if let Some((id, _, Some(_), true)) = &newest {
                    let live: bool = local
                        && tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM grants WHERE approval = ?1 \
                             AND scope = 'once' AND consumed = 0 \
                             AND (expires_ms IS NULL OR expires_ms > ?2))",
                            params![id, now as i64],
                            |r| r.get(0),
                        )?;
                    if live {
                        continue;
                    }
                }
                if nested {
                    return Ok(Outcome::Refused {
                        request: req.clone(),
                        denied: None,
                    });
                }
                let plan = match newest {
                    None => Err(0),
                    Some((id, _, None, _)) => Ok(ApprovalId(id)),
                    Some((_, attempt, Some(_), _)) => Err(attempt + 1),
                };
                plans.push((req, rj, capability, pin, plan));
            }
            let Some(first) = plans.first().map(|p| p.0.clone()) else {
                // The call runs: its leases' ten minutes start now (a later gate of the same
                // call does not extend them).
                tx.execute(
                    "UPDATE grants SET expires_ms = ?2 WHERE scope = 'once' \
                     AND expires_ms IS NULL AND consumed = 0 \
                     AND approval IN (SELECT id FROM approvals WHERE task_id = ?1)",
                    params![task_id, (now + LEASE_MS) as i64],
                )?;
                return Ok(Outcome::Runs);
            };
            let new = plans.iter().filter(|p| p.4.is_err()).count() as i64;
            let pending: i64 = tx.query_row(
                "SELECT COUNT(*) FROM approvals WHERE answer IS NULL",
                [],
                |r| r.get(0),
            )?;
            if new > 0 && pending + new > MAX_PENDING {
                return Ok(Outcome::Refused {
                    request: first,
                    denied: None,
                });
            }
            let mut ids = Vec::new();
            let mut created = Vec::new();
            for (_, rj, capability, pin, plan) in plans {
                let id = match plan {
                    Ok(id) => id,
                    Err(attempt) => {
                        let id = approval_id(task_id, &rj, attempt);
                        tx.execute(
                            "INSERT INTO approvals(id, task_id, tool, request_json, attempt, \
                             created_ms, agent_says, local_network, pinned_ip) \
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                            params![
                                id.0,
                                task_id,
                                tool,
                                rj,
                                attempt,
                                now as i64,
                                agent_says,
                                pin.is_some_and(|p| p.local),
                                pin.map(|p| p.ip.to_string())
                            ],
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
            Outcome::Runs => GateVerdict::Allow {
                lease: self.lease_token(task_id)?,
            },
            Outcome::Refused { request, denied } => {
                self.refused(&request, denied.is_some(), None, false);
                let capability = request.capability().to_string();
                match denied {
                    Some(reason) => GateVerdict::Deny { capability, reason },
                    None => GateVerdict::Required { capability },
                }
            }
            Outcome::Asked { first, created } => {
                if !created.is_empty() {
                    self.changed();
                }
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

    /// Records the user's answer. An allow mints a grant for exactly the card's parameters
    /// (the whole capability when it has none; for `device:intents.open` of an `http(s)` URL
    /// scoped `1h` or `always`, the URL's origin, [`Target::Origin`]); scoped `once`, that grant is a lease on the
    /// approval's task, unopened until its gate lets the call run (ruling O9). A deny scoped `1h` or `always` mints a
    /// capability-wide deny (ruling O3). A deny scoped `once` mints nothing; the gate denies
    /// that task and request from then on. [`ApprovalAnswer::AllowSite`] on a page request
    /// mints `net:<origin>` with [`Target::Any`] instead of the exact page.
    pub fn answer(&self, id: &ApprovalId, answer: ApprovalAnswer) -> Result<Answered, BrokerError> {
        let now = self.clock.now_ms();
        let (allow, site, scope) = match answer {
            ApprovalAnswer::Allow(s) => (true, false, s),
            ApprovalAnswer::AllowSite(s) => (true, true, s),
            ApprovalAnswer::Deny(s) => (false, false, s),
        };
        let decision = if allow { "allow" } else { "deny" };
        let answered = self.policy.with_tx(|tx| {
            let row: Option<(String, String, String, Option<String>, bool)> = tx
                .query_row(
                    "SELECT task_id, tool, request_json, answer, local_network FROM approvals \
                     WHERE id = ?1",
                    [&id.0],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some((task_id, tool, rj, previous, local)) = row else {
                return Ok(Err(BrokerError::UnknownApproval(id.0.clone())));
            };
            if previous.is_some() {
                return Ok(Err(BrokerError::AlreadyAnswered(id.0.clone())));
            }
            if allow && scope == GrantScope::Once && tool == REQUEST_GRANT {
                return Ok(Err(BrokerError::OnceNotAllowed(id.0.clone())));
            }
            let request = request_from_json(&rj)?;
            if local && (site || scope != GrantScope::Once) {
                return Ok(Err(BrokerError::InvalidGrant(format!(
                    "approval {} is for a device on your local network: allow it once or deny it",
                    id.0
                ))));
            }
            if site && !site_allowed(&request) {
                return Ok(Err(BrokerError::InvalidGrant(format!(
                    "approval {} is not for a web page: it cannot be allowed for its site",
                    id.0
                ))));
            }
            tx.execute(
                "UPDATE approvals SET answer = ?2, scope = ?3, answered_ms = ?4 WHERE id = ?1",
                params![id.0, decision, scope.as_str(), now as i64],
            )?;
            if allow || scope != GrantScope::Once {
                let (capability, params) = request.into_parts();
                let target = match params {
                    Params::None => Target::Any,
                    _ if !allow || site => Target::Any,
                    // G2: a lasting answer to an http(s) link covers its origin; any other
                    // scheme has no meaningful origin, so the exact URI.
                    Params::Device { args }
                        if scope != GrantScope::Once
                            && capability
                                == (Capability::Device {
                                    op: DeviceOp::IntentsOpen,
                                }) =>
                    {
                        match args.get("url").and_then(Value::as_str).and_then(crate::device::http_origin) {
                            Some(origin) => Target::Origin(origin),
                            None => Target::Exact(Params::Device { args }),
                        }
                    }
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
        self.changed();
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
                "SELECT id, task_id, tool, request_json, agent_says, created_ms, local_network, \
                 pinned_ip IS NOT NULL FROM approvals WHERE answer IS NULL ORDER BY created_ms, rowid",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, bool>(6)?,
                    r.get::<_, bool>(7)?,
                ))
            })?;
            rows.map(|row| {
                let (id, task_id, tool, rj, agent_says, created, local, pinned) = row?;
                let request = request_from_json(&rj)?;
                // The sentence names a pinned device even where the card keeps its page and site
                // options (a same-origin hop inside a pinned device, not `local_network`), so
                // the user sees the address is on the LAN before granting the site.
                let description = match local_host(&request).filter(|_| local || pinned) {
                    Some(host) => format!(
                        "This redirect goes to a device on your local network ({host}). {}",
                        card_description(&request)
                    ),
                    None => card_description(&request),
                };
                Ok(PendingApproval {
                    once_allowed: tool != REQUEST_GRANT,
                    site_allowed: !local && site_allowed(&request),
                    local_network: local,
                    id: ApprovalId(id),
                    task_id,
                    tool,
                    description,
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

/// Delivers an answer to its parked task on the live runtime (and marks it delivered).
pub(crate) type Deliver = Arc<dyn Fn(Answered) -> BoxFuture<'static, ()> + Send + Sync>;

/// The trusted UI→core approval channel. Offline, it records answers, which the next boot
/// delivers; [`ApprovalChannel::with_delivery`] (from `Agent::approvals`) also delivers each
/// answer to the running runtime at once.
#[derive(Clone)]
pub struct ApprovalChannel {
    broker: Arc<Broker>,
    deliver: Option<Deliver>,
}

impl ApprovalChannel {
    pub fn offline(broker: Arc<Broker>) -> Self {
        Self {
            broker,
            deliver: None,
        }
    }

    pub(crate) fn with_delivery(broker: Arc<Broker>, deliver: Deliver) -> Self {
        Self {
            broker,
            deliver: Some(deliver),
        }
    }

    pub fn pending(&self) -> Result<Vec<PendingApproval>, PolicyError> {
        self.broker.pending()
    }

    /// Records the answer, then delivers it when this channel has a live runtime. A failed
    /// delivery is retried at the next boot.
    pub async fn answer(&self, id: &ApprovalId, a: ApprovalAnswer) -> Result<(), BrokerError> {
        let answered = self.broker.answer(id, a)?;
        if let Some(deliver) = &self.deliver {
            deliver(answered).await;
        }
        Ok(())
    }

    /// Bulk dismiss: answers every pending approval `Deny(Once)`, so each parked call wakes
    /// and is blocked. Returns how many it dismissed.
    pub async fn dismiss_all(&self) -> Result<usize, BrokerError> {
        let mut n = 0;
        for p in self.broker.pending()? {
            match self
                .answer(&p.id, ApprovalAnswer::Deny(GrantScope::Once))
                .await
            {
                Ok(()) => n += 1,
                // Answered meanwhile (another channel, or its task ended).
                Err(BrokerError::AlreadyAnswered(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(n)
    }
}

/// Text the trusted approval card may show as given: no [card-unsafe](card_unsafe) character.
fn card_safe(s: &str) -> bool {
    !s.chars().any(card_unsafe)
}

/// The agent's text for the card: line breaks and tabs (`\n`, `\r`, `\t`, U+2028, U+2029)
/// become spaces; `None` if any other card-unsafe character remains.
fn normalize_agent_says(s: &str) -> Option<String> {
    let s: String = s
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            c => c,
        })
        .collect();
    card_safe(&s).then_some(s)
}

/// `broker_check` arguments, from the runtime's `beforeTool` gate.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckArgs {
    task_id: String,
    tool: String,
    requests: Vec<Value>,
    agent_says: Option<String>,
    #[serde(default)]
    nested: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskEndedArgs {
    task_id: String,
}

impl Broker {
    /// The lease token of task `task_id`: its existing one, or a new one (128 random bits, 32
    /// hex digits).
    fn lease_token(&self, task_id: &str) -> Result<String, PolicyError> {
        let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(token) = tokens.by_task.get(task_id) {
            return Ok(token.clone());
        }
        let mut b = [0u8; 16];
        getrandom::fill(&mut b)
            .map_err(|e| PolicyError::Corrupt(format!("no randomness for a lease token: {e}")))?;
        let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
        tokens.by_task.insert(task_id.to_owned(), token.clone());
        tokens.by_token.insert(token.clone(), task_id.to_owned());
        Ok(token)
    }

    /// The task a live lease token names; `None` for an unknown or ended token.
    pub fn lease_task(&self, token: &str) -> Option<String> {
        let tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        tokens.by_token.get(token).cloned()
    }

    /// Ends task `task_id` (its tool call ended): its lease token, its leases (ruling O9) and
    /// its pinned redirect hops end, and its pending approvals are cancelled, so they leave the pending list (and its
    /// cap) and are never delivered. Returns how many approvals it cancelled.
    pub fn cancel_task(&self, task_id: &str) -> Result<usize, PolicyError> {
        {
            let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(token) = tokens.by_task.remove(task_id) {
                tokens.by_token.remove(&token);
            }
            tokens.local_hops.remove(task_id);
        }
        let now = self.clock.now_ms();
        let cancelled = self.policy.with_tx(|tx| {
            tx.execute(
                "UPDATE grants SET consumed = 1 WHERE scope = 'once' AND consumed = 0 \
                 AND approval IN (SELECT id FROM approvals WHERE task_id = ?1)",
                [task_id],
            )?;
            Ok(tx.execute(
                "UPDATE approvals SET answer = 'cancelled', answered_ms = ?2, delivered = 1 \
                 WHERE task_id = ?1 AND answer IS NULL",
                params![task_id, now as i64],
            )?)
        })?;
        if cancelled > 0 {
            self.changed();
        }
        Ok(cancelled)
    }

    /// The `broker_check` verdict as JSON: `allow` (with the lease token), `deny` (with the capability and the
    /// [`DenyReason`]) or `required` (with the capability),
    /// `ask` (with the approval id), or `invalid` (with why) for a request that does not
    /// validate, which creates no approval.
    fn check_json(&self, json: &str) -> Result<Value, String> {
        let mut args: CheckArgs = serde_json::from_str(json)
            .map_err(|e| format!("BadHandle: bad broker_check arguments: {e}"))?;
        // The tool name and the agent's text are shown on the approval card: no control or
        // format (bidi, zero-width) characters, bounded length.
        if !card_safe(&args.tool) {
            return Ok(json!({
                "verdict": "invalid",
                "detail": "tool name contains control or format characters",
            }));
        }
        if let Some(says) = &args.agent_says {
            // `gate` cuts it to length after this.
            match normalize_agent_says(says) {
                Some(s) => args.agent_says = Some(s),
                None => {
                    return Ok(json!({
                        "verdict": "invalid",
                        "detail": "agent text contains control or format characters",
                    }))
                }
            }
        }
        args.tool = args.tool.chars().take(MAX_TOOL_NAME).collect();
        let mut reqs = Vec::with_capacity(args.requests.len());
        for r in args.requests {
            let parsed = serde_json::from_value::<wire::CapabilityRequest>(r)
                .map_err(|e| e.to_string())
                .and_then(|w| CapabilityRequest::try_from(w).map_err(|e| e.to_string()));
            match parsed {
                Ok(req) => reqs.push(req),
                Err(detail) => {
                    return Ok(json!({
                        "verdict": "invalid",
                        "detail": format!("invalid capability request: {detail}"),
                    }))
                }
            }
        }
        let verdict = self
            .gate(
                &args.task_id,
                &args.tool,
                &reqs,
                args.agent_says,
                args.nested,
            )
            .map_err(|e| format!("CapabilityDenied: {e}"))?;
        Ok(match verdict {
            GateVerdict::Allow { lease } => json!({ "verdict": "allow", "lease": lease }),
            GateVerdict::Deny { capability, reason } => {
                json!({ "verdict": "deny", "capability": capability, "reason": reason.as_str() })
            }
            GateVerdict::Ask { approval_id } => {
                json!({ "verdict": "ask", "approvalId": approval_id.0 })
            }
            GateVerdict::Required { capability } => {
                json!({ "verdict": "required", "capability": capability })
            }
        })
    }

    /// The approval host functions: `broker_check` (the `beforeTool` gate) and
    /// `broker_task_ended` (a gated tool call ended; see [`Broker::cancel_task`]).
    pub(crate) fn host_fns(self: &Arc<Self>) -> HostTable {
        let mut t = HostTable::new();
        let b = self.clone();
        let check: HostFn = json_host_fn(move |json: String| {
            let res = b.check_json(&json).map(|v| v.to_string());
            async move { res }
        });
        t.insert("broker_check".into(), check);
        let b = self.clone();
        let ended: HostFn = json_host_fn(move |json: String| {
            let res = serde_json::from_str::<TaskEndedArgs>(&json)
                .map_err(|e| format!("BadHandle: bad broker_task_ended arguments: {e}"))
                .and_then(|a| b.cancel_task(&a.task_id).map_err(|e| e.to_string()))
                .map(|n| n.to_string());
            async move { res }
        });
        t.insert("broker_task_ended".into(), ended);
        t
    }
}
