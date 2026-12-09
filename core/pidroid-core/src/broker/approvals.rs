//! Approvals: the `beforeTool` gate, answers from the trusted channel, and their delivery
//! (spec §7.3 "Approvals").

use std::net::IpAddr;
use std::sync::Arc;

use futures::future::BoxFuture;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::capability::{
    card_description, card_unsafe, card_what, Capability, CapabilityRequest, DeviceOp, Mode, Params,
};
use super::grants::{insert_grant, request_from_json, request_json, Leases};
use super::{
    calendar_scoped, site, Broker, BrokerError, CardExtras, GrantScope, GrantSpec, HopPin,
    StoredPin, Target, LEASE_MS,
};
use crate::calendar::{CalendarChoice, CalendarSet};
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError};
use crate::runtime::{json_host_fn, HostFn, HostTable};

/// At this many pending approvals, `gate` refuses instead of asking (Global Constraints).
const MAX_PENDING: i64 = 100;
/// `agent_says` is cut to this many characters.
const MAX_AGENT_SAYS: usize = 500;
/// Whether `tool` may name a gated call: 1-64 characters of `[A-Za-z0-9_.-]`. The name opens
/// the approval card's line ("`<tool>` wants to …"), so it must not read as words (no spaces,
/// no punctuation that could end a sentence). It is the model providers' tool-name rule
/// (`^[a-zA-Z0-9_-]{1,64}$`, the Anthropic Messages API's `tools[].name`; the extension
/// manifest keeps exactly that, `ext::manifest::is_tool_name`) plus `.`: upstream's internal
/// codemode tools are gated under dotted names, `pi.codemode.models.classify` and
/// `pi.codemode.models.generateImages` (pi-durable 1.8.0 `dist/codemode/models.js` L4–6).
pub(crate) fn is_gated_tool_name(tool: &str) -> bool {
    (1..=64).contains(&tool.len())
        && tool
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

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
    /// local network, `local_network` or not, starts with the sentence that says so. The
    /// notification's text; the card shows [`PendingApproval::what`] instead.
    pub description: String,
    /// The card's one line ([`card_what`], Rust-owned text): "`<tool>` wants to …", naming a
    /// hop pinned to a device on the local network as one, `local_network` or not.
    pub what: String,
    /// The byte range in [`PendingApproval::what`] of the tool's name, which the card sets
    /// apart as code.
    pub what_tool: std::ops::Range<usize>,
    /// The byte range in [`PendingApproval::what`] of the host the request goes to, which the
    /// card shows bold; `None` when the line names none.
    pub what_host: Option<std::ops::Range<usize>>,
    /// The agent's explanation, shown marked "the agent says".
    pub agent_says: Option<String>,
    pub created_ms: u64,
    /// Whether `Allow(Once)` is an answer this card takes (false for [`REQUEST_GRANT`]); a UI
    /// hides the option when it is not.
    pub once_allowed: bool,
    /// Whether [`ApprovalAnswer::AllowSite`] is an answer this card takes: the request is a
    /// page request (`net` with [`Params::Net`], method `GET`) and not `local_network`.
    pub site_allowed: bool,
    /// The registrable domain ([`site::domain_of`]) when [`ApprovalAnswer::AllowSubdomains`]
    /// is an answer this card takes ([`subdomain_offer`]): a page request to a host with a
    /// registrable domain, not a local-network hop and not pinned to a LAN device. `None`
    /// otherwise; a UI hides the option then.
    pub domain: Option<String>,
    /// A redirect hop to a device on the user's local network (a private, loopback or
    /// link-local address, from another origin; see the egress module docs): the card takes only
    /// `Allow(Once)` and `Deny(Once)`, and its description says where the hop goes.
    pub local_network: bool,
    /// A `net` card's saved keys that requests to its origin can use (spec C22): the
    /// broker's key-note lookup ([`Broker::set_key_notes`]) of the request's origin, read once
    /// when the card is filed and stored with it, so the card says what it said when the user
    /// first saw it. Empty for every other capability.
    pub uses_keys: Vec<String>,
    /// The address egress pinned the hop to, for a hop pinned to a device on the local network
    /// (`local_network` or not; stored on the approval): [`PendingApproval::what`] and the
    /// card's `url` name the host as `<host> (<pinned IP>)` (W3 C4). `None` otherwise.
    pub pinned_ip: Option<IpAddr>,
    /// The site button's text when the card's "Once" would not apply to a site answer
    /// ([`SITE_FOR_HOUR`]: the trusted UI answers the site button with Once selected as
    /// `AllowSite(OneHour)`, [`crate::ui::api::approval::answer_of`]); `None` when the button
    /// answers with the duration selected (no site button, or no "Once" on the card).
    pub site_label: Option<String>,
    /// The "Allow site and subdomains" button's text on the same terms ([`DOMAIN_FOR_HOUR`]:
    /// with Once selected the trusted UI answers it as `AllowSubdomains(OneHour)`); `None`
    /// when the card offers no such button or no "Once".
    pub domain_label: Option<String>,
    /// A calendar card's picker (P1), stored when it was filed: the calendars to choose from,
    /// `selected` the ones shown checked. Its answer is [`Broker::answer_calendars`]; a plain
    /// `Allow` takes the selected ones (P5). Empty on every other card.
    pub calendars: Vec<CalendarChoice>,
}

/// The site button's text on a card whose "Once" a site answer does not take (Copy, W3 C4).
pub const SITE_FOR_HOUR: &str = "Allow site for 1 hour";
/// The subdomain button's text on a card whose "Once" a site answer does not take (W3 C4).
pub const DOMAIN_FOR_HOUR: &str = "Allow site and subdomains for 1 hour";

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
    /// A page card with a [`PendingApproval::domain`]: mints `net:<subdomain_origin>`
    /// ([`site::subdomain_origin`]) with [`Target::Subdomains`] in `scope` (`Once`: a lease on
    /// the call). [`BrokerError::InvalidGrant`] otherwise; `Once` on a [`REQUEST_GRANT`] card
    /// is [`BrokerError::OnceNotAllowed`], as for `Allow`.
    AllowSubdomains(GrantScope),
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

    /// What a refusal for this reason says after `CapabilityDenied: `, before the request: the
    /// same words the JS gate shows for a declared request's deny (`approvals.ts`
    /// `DENY_TEXT`), so a host call's deny (a redirect hop's card, say) reads as the first
    /// card's, and a deny a permission setting or the default decided stays apart from the
    /// user's answer.
    pub fn text(self) -> &'static str {
        match self {
            Self::Default => "Not allowed",
            Self::Grant => "Blocked by a permission setting",
            Self::Answer => "Denied by the user",
        }
    }

    /// The capability a refusal's text (after `CapabilityDenied: ` or `CapabilityRequired: `)
    /// names: its first word, past the deny reason [`DenyReason::text`] puts first.
    pub fn refused_capability(what: &str) -> &str {
        let rest = [Self::Default, Self::Grant, Self::Answer]
            .iter()
            .find_map(|r| {
                what.strip_prefix(r.text())
                    .and_then(|x| x.strip_prefix(": "))
            })
            .unwrap_or(what);
        rest.split(' ').next().unwrap_or_default()
    }
}

/// Whether `req` is a page request, which "Allow this site" can grant for its origin. Only a
/// `GET`: a site grant covers every method, so a card for another method never offers it.
fn site_allowed(req: &CapabilityRequest) -> bool {
    matches!(req.params(), Params::Net { method, .. } if method == "GET")
}

/// The one test (preflight P2) for "site and subdomains", shared by [`Broker::pending`] (the
/// card's `domain`) and [`Broker::answer`] (which refuses `AllowSubdomains` on `None`): the
/// `net:` origin a subdomain grant for `req` is stored under, when `req` is a page request
/// ([`site_allowed`]), not a `local` hop, not `pinned` to a LAN device, and its host has a
/// registrable domain ([`site::subdomain_origin`]).
fn subdomain_offer(req: &CapabilityRequest, local: bool, pinned: bool) -> Option<String> {
    if local || pinned || !site_allowed(req) {
        return None;
    }
    let Params::Net { url, .. } = req.params() else {
        return None;
    };
    site::subdomain_origin(&url::Url::parse(url).ok()?)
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
    Ask { approval_id: ApprovalId },
    /// Fail with `CapabilityRequired`: [`MAX_PENDING`] approvals are pending already.
    Required { capability: String },
}

/// Opens the `once` leases of tool call `task_id` that are not opened yet: their
/// [`LEASE_MS`] start at `now`.
fn open_task_leases(tx: &Connection, task_id: &str, now: u64) -> Result<(), PolicyError> {
    tx.execute(
        "UPDATE grants SET expires_ms = ?2 WHERE scope = 'once' \
         AND expires_ms IS NULL AND consumed = 0 \
         AND approval IN (SELECT id FROM approvals WHERE task_id = ?1)",
        params![task_id, (now + LEASE_MS) as i64],
    )?;
    Ok(())
}

/// How many approvals wait for the user.
fn pending_count(tx: &Connection) -> Result<i64, PolicyError> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM approvals WHERE answer IS NULL",
        [],
        |r| r.get(0),
    )?)
}

/// Files the approval of attempt `attempt` of tool call `task_id` (of `tool`) for `req`,
/// storing `pin` (whether it is a local-network card, and the address it connects to),
/// `uses_keys` ([`PendingApproval::uses_keys`]) and `extras` (a calendar card's picker,
/// [`PendingApproval::calendars`]: JSON, `NULL` when empty).
#[allow(clippy::too_many_arguments)]
fn insert_approval(
    tx: &Connection,
    task_id: &str,
    tool: &str,
    req: &CapabilityRequest,
    attempt: i64,
    pin: Option<HopPin>,
    agent_says: Option<&str>,
    uses_keys: &[String],
    extras: &CardExtras,
    now: u64,
) -> Result<ApprovalId, PolicyError> {
    let rj = request_json(req);
    let id = approval_id(task_id, &rj, attempt);
    let uses_keys = (!uses_keys.is_empty()).then(|| json!(uses_keys).to_string());
    let calendars = (!extras.calendars.is_empty()).then(|| json!(extras.calendars).to_string());
    tx.execute(
        "INSERT INTO approvals(id, task_id, tool, request_json, attempt, \
         created_ms, agent_says, local_network, pinned_ip, uses_keys, calendars) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            id.0,
            task_id,
            tool,
            rj,
            attempt,
            now as i64,
            agent_says,
            pin.is_some_and(|p| p.local),
            pin.map(|p| p.ip.to_string()),
            uses_keys,
            calendars
        ],
    )?;
    Ok(id)
}

fn approval_id(task_id: &str, request_json: &str, attempt: i64) -> ApprovalId {
    // JSON-encoded, so no choice of task id can collide with another (task, request) pair.
    let input = serde_json::to_string(&(task_id, request_json, attempt)).expect("serializes");
    let digest = Sha256::digest(input.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    ApprovalId(format!("apr_{hex}"))
}

/// What one request of a tool call needs ([`Broker::file_approval`] before its insert).
enum Planned {
    /// Allowed now, counting every lease of the call (opened or not).
    Runs,
    Denied(DenyReason),
    /// It asks, on this pending approval.
    Existing(ApprovalId),
    /// It asks, on a new approval with this attempt, storing this pin.
    New {
        attempt: i64,
        pin: Option<HopPin>,
    },
}

/// What [`Broker::file_approval`] did for one request of a live tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Filed {
    /// Allowed now: the call's leases were opened, so a host call of it is authorized.
    Runs,
    Denied(DenyReason),
    /// It waits for the user on this approval; `created` when this call filed it (the
    /// approval list changed and the request is audited as `ApprovalRequested`).
    Pending {
        id: ApprovalId,
        created: bool,
    },
    /// It asks, but [`MAX_PENDING`] approvals are pending already: no approval was filed.
    Full,
}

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
    /// The `beforeTool` gate for one tool call of `tool` declaring `reqs` (none for a tool
    /// that declares nothing: its call still gets its lease token).
    ///
    /// - `Allow` when every request is allowed now, counting this task's leases (ruling O9),
    ///   whose [`LEASE_MS`] start then: the tool call runs, named by the returned lease token.
    /// - `Deny` when one is denied, by a grant, a default or a deny answer to this task's
    ///   approval, with the [`DenyReason`]. It is audited like an `authorize` refusal.
    /// - Otherwise each request that asks gets an approval (idempotent per task, request and
    ///   attempt), and the first is returned to park on. An approval answered allow whose
    ///   grant no longer covers the request is followed by a new attempt. A nested call (a
    ///   codemode script's) asks like any call.
    /// - At [`MAX_PENDING`] pending approvals, `Required` instead: the only `Required`.
    /// - A redirect hop pinned as local (a local-network hop egress pinned, or stored on
    ///   this task's approval) is allowed only by this task's local-network approval for it,
    ///   answered `Allow(Once)`, while its lease lives: no other grant or lease covers it, so it
    ///   asks on a card marked `local_network` (a deny still wins). The approval stores the
    ///   pinned address (also of a same-origin hop inside a pinned device, which otherwise
    ///   follows the normal rules), so after a restart the hop is still pinned; one with no
    ///   valid stored address is denied.
    ///
    /// Each request is planned as [`Broker::file_approval`] plans it, but nothing is filed
    /// unless no request is denied, and the pending cap counts the call's new approvals
    /// together. The gate never adds an Inbox notice: every refusal goes back to the call.
    ///
    /// A [`calendar_scoped`] request that would ask is denied with [`DenyReason::Default`]
    /// (R19, G14): the gate has no device to list calendars for the card's picker, and a
    /// pickerless card could not be allowed (P4). One a grant already covers runs.
    pub fn gate(
        &self,
        task_id: &str,
        tool: &str,
        reqs: &[CapabilityRequest],
        agent_says: Option<String>,
    ) -> Result<GateVerdict, PolicyError> {
        // Fails closed on a name the card could not show as a name ([`is_gated_tool_name`]),
        // whoever called: no call runs and no card is filed under it.
        if !is_gated_tool_name(tool) {
            return Ok(GateVerdict::Deny {
                capability: reqs
                    .first()
                    .map(|r| r.capability().to_string())
                    .unwrap_or_default(),
                reason: DenyReason::Default,
            });
        }
        let agent_says = agent_says.map(|s| s.chars().take(MAX_AGENT_SAYS).collect::<String>());
        let now = self.clock.now_ms();
        let outcome = self.policy.with_tx(|tx| {
            // The requests that ask: an existing pending approval, or the attempt to create.
            let mut plans: Vec<(&CapabilityRequest, Planned)> = Vec::new();
            for req in reqs {
                let plan = match self.plan_request(tx, task_id, req, None)? {
                    Planned::New { .. } | Planned::Existing(_)
                        if calendar_scoped(&req.capability().to_string()) =>
                    {
                        Planned::Denied(DenyReason::Default)
                    }
                    plan => plan,
                };
                match plan {
                    Planned::Runs => {}
                    Planned::Denied(reason) => {
                        return Ok(Outcome::Refused {
                            request: req.clone(),
                            denied: Some(reason),
                        })
                    }
                    plan => plans.push((req, plan)),
                }
            }
            let Some(first) = plans.first().map(|p| p.0.clone()) else {
                // The call runs: its leases' ten minutes start now (a later gate of the same
                // call does not extend them).
                open_task_leases(tx, task_id, now)?;
                return Ok(Outcome::Runs);
            };
            let new = plans
                .iter()
                .filter(|p| matches!(p.1, Planned::New { .. }))
                .count() as i64;
            if new > 0 && pending_count(tx)? + new > MAX_PENDING {
                return Ok(Outcome::Refused {
                    request: first,
                    denied: None,
                });
            }
            let mut ids = Vec::new();
            let mut created = Vec::new();
            for (req, plan) in plans {
                let id = match plan {
                    Planned::Existing(id) => id,
                    Planned::New { attempt, pin } => {
                        let id = insert_approval(
                            tx,
                            task_id,
                            tool,
                            req,
                            attempt,
                            pin,
                            agent_says.as_deref(),
                            &self.uses_keys(req),
                            &CardExtras::default(),
                            now,
                        )?;
                        created.push((id.clone(), req.capability().to_string()));
                        id
                    }
                    Planned::Runs | Planned::Denied(_) => unreachable!("not kept"),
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
                lease: self.lease_token(task_id, tool)?,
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
                self.filed(created, None);
                GateVerdict::Ask { approval_id: first }
            }
        })
    }

    /// After a commit that filed `created` approvals: the approval list changed, and each is
    /// audited as `ApprovalRequested`, under extension `ext` when an extension's host call filed
    /// it.
    pub(super) fn filed(&self, created: Vec<(ApprovalId, String)>, ext: Option<&str>) {
        if created.is_empty() {
            return;
        }
        self.changed();
        for (id, capability) in created {
            self.policy.record(AuditEvent {
                ext: ext.map(str::to_owned),
                kind: AuditKind::ApprovalRequested {
                    id: id.0,
                    capability,
                },
            });
        }
    }

    /// What denies request `req` of tool call `task_id` now, if anything (a deny grant, the
    /// default, or a deny answer to this task's approval for it), as [`Broker::file_approval`]
    /// would find, filing nothing.
    pub(super) fn denied_now(
        &self,
        tx: &Connection,
        task_id: &str,
        req: &CapabilityRequest,
        pin: Option<HopPin>,
    ) -> Result<Option<DenyReason>, PolicyError> {
        Ok(match self.plan_request(tx, task_id, req, pin)? {
            Planned::Denied(reason) => Some(reason),
            _ => None,
        })
    }

    /// Plans request `req` of tool call `task_id`, in `tx`. `pin` is the hop's pin as egress
    /// found it; `None` takes the call's own ([`Broker::hop_pin`]: stored on this task's
    /// approval for `req`).
    fn plan_request(
        &self,
        tx: &Connection,
        task_id: &str,
        req: &CapabilityRequest,
        pin: Option<HopPin>,
    ) -> Result<Planned, PolicyError> {
        let now = self.clock.now_ms();
        // A local hop counts no grant or lease but its own card's (below), so a deny answer
        // to its card is found before any grant could allow it. A same-origin hop inside a
        // pinned device keeps its pin but follows the normal rules.
        let pin = match pin {
            Some(pin) => Some(pin),
            None => match self.hop_pin(tx, task_id, req)? {
                StoredPin::Public => None,
                StoredPin::Pinned(pin) => Some(pin),
                StoredPin::Unpinned => return Ok(Planned::Denied(DenyReason::Default)),
            },
        };
        let local = pin.is_some_and(|p| p.local);
        let leases = if local {
            Leases::None
        } else {
            Leases::OfCall(task_id)
        };
        match self.evaluate(tx, req, leases, pin.is_some())? {
            (Mode::Allow, _) if !local => return Ok(Planned::Runs),
            (Mode::Deny, None) => return Ok(Planned::Denied(DenyReason::Default)),
            (Mode::Deny, Some(_)) => return Ok(Planned::Denied(DenyReason::Grant)),
            _ => {}
        }
        let newest: Option<(String, i64, Option<String>, bool)> = tx
            .query_row(
                "SELECT id, attempt, answer, local_network FROM approvals \
                 WHERE task_id = ?1 AND request_json = ?2 \
                 ORDER BY attempt DESC LIMIT 1",
                params![task_id, request_json(req)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        // A deny answer to this task's approval holds for nested calls too.
        if matches!(&newest, Some((_, _, Some(a), _)) if a == "deny") {
            return Ok(Planned::Denied(DenyReason::Answer));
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
                return Ok(Planned::Runs);
            }
        }
        Ok(match newest {
            None => Planned::New { attempt: 0, pin },
            Some((id, _, None, _)) => Planned::Existing(ApprovalId(id)),
            Some((_, attempt, Some(_), _)) => Planned::New {
                attempt: attempt + 1,
                pin,
            },
        })
    }

    /// One request `req` of live tool call `task_id` (of `tool`) that needs the user, in `tx`:
    /// the gate's per-request planning and insert, for a host call that asks while its call
    /// runs ([`Broker::ask`], the VFS).
    /// - [`Filed::Runs`] when it is allowed now, counting the call's unopened leases too (an
    ///   answer given while PiDroid was stopped); those leases are opened, as the gate opens
    ///   them when a call runs.
    /// - [`Filed::Denied`] for a deny (default, grant, or an answer to this task's approval).
    /// - [`Filed::Pending`] with this task's pending approval for exactly `req`, or a new one
    ///   (attempt after the newest answered one), which stores `pin`: the local-network card
    ///   for a local hop.
    /// - [`Filed::Full`] when a new one would pass [`MAX_PENDING`].
    ///
    /// A new approval stores `extras` (a calendar card's picker).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn file_approval(
        &self,
        tx: &Connection,
        task_id: &str,
        tool: &str,
        req: &CapabilityRequest,
        pin: Option<HopPin>,
        agent_says: Option<&str>,
        extras: &CardExtras,
    ) -> Result<Filed, PolicyError> {
        let now = self.clock.now_ms();
        Ok(match self.plan_request(tx, task_id, req, pin)? {
            Planned::Runs => {
                open_task_leases(tx, task_id, now)?;
                Filed::Runs
            }
            Planned::Denied(reason) => Filed::Denied(reason),
            Planned::Existing(id) => Filed::Pending { id, created: false },
            Planned::New { .. } if pending_count(tx)? + 1 > MAX_PENDING => Filed::Full,
            Planned::New { attempt, pin } => Filed::Pending {
                id: insert_approval(
                    tx,
                    task_id,
                    tool,
                    req,
                    attempt,
                    pin,
                    agent_says,
                    &self.uses_keys(req),
                    extras,
                    now,
                )?,
                created: true,
            },
        })
    }

    /// Records the user's answer. An allow mints a grant for exactly the card's parameters
    /// (the whole capability when it has none; for `device:intents.open` of an `http(s)` URL
    /// scoped `1h` or `always`, the URL's origin, [`Target::Origin`]); scoped `once`, that grant is a lease on the
    /// approval's task, unopened until its gate lets the call run (ruling O9). A deny scoped `1h` or `always` mints a
    /// capability-wide deny (ruling O3). A deny scoped `once` mints nothing; the gate denies
    /// that task and request from then on. [`ApprovalAnswer::AllowSite`] on a page request
    /// mints `net:<origin>` with [`Target::Any`] instead of the exact page;
    /// [`ApprovalAnswer::AllowSubdomains`] on a card that offers it ([`subdomain_offer`])
    /// mints `net:<registrable domain's origin>` with [`Target::Subdomains`].
    ///
    /// On a calendar card ([`calendar_scoped`]) an `Allow` mints [`Target::Calendars`] of the
    /// calendars it shows checked (P5: an answer from the notification, which has no picker);
    /// with none checked it is [`BrokerError::InvalidGrant`] and the card stays pending.
    pub fn answer(&self, id: &ApprovalId, answer: ApprovalAnswer) -> Result<Answered, BrokerError> {
        self.answer_card(id, answer, None)
    }

    /// The user's answer on a calendar card's picker: allows the calendars `picked` (ids on the
    /// card) in `scope`, minting [`Target::Calendars`] of them with the card's names (`Once`: a
    /// lease on the call, as [`Broker::answer`] mints one). Refused
    /// ([`BrokerError::InvalidGrant`]) for a card without calendars, an empty `picked`, or an id
    /// not on the card. Audited as an `allow` answer (R25).
    pub fn answer_calendars(
        &self,
        id: &ApprovalId,
        scope: GrantScope,
        picked: &[String],
    ) -> Result<Answered, BrokerError> {
        self.answer_card(id, ApprovalAnswer::Allow(scope), Some(picked))
    }

    /// [`Broker::answer`], or with `picked` [`Broker::answer_calendars`].
    fn answer_card(
        &self,
        id: &ApprovalId,
        answer: ApprovalAnswer,
        picked: Option<&[String]>,
    ) -> Result<Answered, BrokerError> {
        let now = self.clock.now_ms();
        let (allow, site, subdomains, scope) = match answer {
            ApprovalAnswer::Allow(s) => (true, false, false, s),
            ApprovalAnswer::AllowSite(s) => (true, true, false, s),
            ApprovalAnswer::AllowSubdomains(s) => (true, true, true, s),
            ApprovalAnswer::Deny(s) => (false, false, false, s),
        };
        let decision = if allow { "allow" } else { "deny" };
        let answered = self.policy.with_tx(|tx| {
            type Row = (
                String,
                String,
                String,
                Option<String>,
                bool,
                bool,
                Option<String>,
            );
            let row: Option<Row> = tx
                .query_row(
                    "SELECT task_id, tool, request_json, answer, local_network, \
                     pinned_ip IS NOT NULL, calendars FROM approvals WHERE id = ?1",
                    [&id.0],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                        ))
                    },
                )
                .optional()?;
            let Some((task_id, tool, rj, previous, local, pinned, choices)) = row else {
                return Ok(Err(BrokerError::UnknownApproval(id.0.clone())));
            };
            if previous.is_some() {
                return Ok(Err(BrokerError::AlreadyAnswered(id.0.clone())));
            }
            if allow && scope == GrantScope::Once && tool == REQUEST_GRANT {
                return Ok(Err(BrokerError::OnceNotAllowed(id.0.clone())));
            }
            let request = request_from_json(&rj)?;
            // The button the answer came from, for the audit row (a site answer and a page
            // answer told apart).
            let button = match answer {
                ApprovalAnswer::Deny(_) => "deny",
                ApprovalAnswer::AllowSite(_) => "site",
                ApprovalAnswer::AllowSubdomains(_) => "domain",
                ApprovalAnswer::Allow(_) if local => "once",
                ApprovalAnswer::Allow(_) if site_allowed(&request) => "page",
                ApprovalAnswer::Allow(_) => "allow",
            };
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
            // The calendars a calendar card's allow grants (P3, P5).
            let choices = calendar_choices(&id.0, choices)?;
            let calendars = match picked {
                Some(picked) => match picked_set(&id.0, &choices, picked) {
                    Ok(set) => Some(set),
                    Err(why) => return Ok(Err(BrokerError::InvalidGrant(why))),
                },
                None if allow && !site && calendar_scoped(&request.capability().to_string()) => {
                    let selected: CalendarSet = CalendarSet(
                        choices
                            .iter()
                            .filter(|c| c.selected)
                            .map(|c| (c.id.clone(), c.name.clone()))
                            .collect(),
                    );
                    if selected.0.is_empty() {
                        return Ok(Err(BrokerError::InvalidGrant(
                            "choose calendars in PiDroid".into(),
                        )));
                    }
                    Some(selected)
                }
                None => None,
            };
            if let Some(Err(why)) = calendars.as_ref().map(CalendarSet::check) {
                return Ok(Err(BrokerError::InvalidGrant(why)));
            }
            // The registrable domain's capability, for `AllowSubdomains` (preflight P2).
            let domain = match subdomain_offer(&request, local, pinned) {
                Some(origin) if subdomains => Some(Capability::Net { origin }),
                None if subdomains => {
                    return Ok(Err(BrokerError::InvalidGrant(format!(
                        "approval {} cannot be allowed for its site and subdomains",
                        id.0
                    ))))
                }
                _ => None,
            };
            tx.execute(
                "UPDATE approvals SET answer = ?2, scope = ?3, answered_ms = ?4 WHERE id = ?1",
                params![id.0, decision, scope.as_str(), now as i64],
            )?;
            if allow || scope != GrantScope::Once {
                let (capability, params) = request.into_parts();
                let target = match params {
                    _ if domain.is_some() => Target::Subdomains,
                    _ if calendars.is_some() => {
                        Target::Calendars(calendars.expect("checked by the guard"))
                    }
                    // Plan 2e decision 2: a "Once" answer to an MCP call never covers other
                    // arguments; without any it covers only requests without any.
                    Params::None
                        if allow
                            && scope == GrantScope::Once
                            && matches!(capability, Capability::Mcp { .. }) =>
                    {
                        Target::Exact(Params::None)
                    }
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
                        match args
                            .get("url")
                            .and_then(Value::as_str)
                            .and_then(crate::device::http_origin)
                        {
                            Some(origin) => Target::Origin(origin),
                            None => Target::Exact(Params::Device { args }),
                        }
                    }
                    // Plan 2e decision 2: a lasting answer to an MCP call covers the tool with
                    // any arguments; `Once` covers exactly the card's.
                    Params::Mcp { .. } if scope != GrantScope::Once => Target::Any,
                    p => Target::Exact(p),
                };
                let capability = domain.unwrap_or(capability);
                let spec = GrantSpec {
                    capability,
                    target,
                    mode: if allow { Mode::Allow } else { Mode::Deny },
                    scope,
                };
                insert_grant(tx, &spec, now, Some(id))?;
            }
            Ok(Ok((
                Answered {
                    id: id.clone(),
                    task_id,
                    allow,
                },
                button,
            )))
        })??;
        let (answered, button) = answered;
        self.changed();
        self.answered(id);
        self.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::ApprovalAnswered {
                id: id.0.clone(),
                decision: decision.into(),
                scope: scope.as_str().into(),
                answer: button.into(),
            },
        });
        Ok(answered)
    }

    /// Unanswered approvals, oldest first.
    pub fn pending(&self) -> Result<Vec<PendingApproval>, PolicyError> {
        self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT id, task_id, tool, request_json, agent_says, created_ms, local_network, \
                 pinned_ip, uses_keys, calendars FROM approvals WHERE answer IS NULL \
                 ORDER BY created_ms, rowid",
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
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            })?;
            rows.map(|row| {
                let (id, task_id, tool, rj, agent_says, created, local, pinned_ip, keys, calendars) =
                    row?;
                let calendars = calendar_choices(&id, calendars)?;
                let request = request_from_json(&rj)?;
                let pinned_ip = match pinned_ip {
                    Some(ip) => Some(ip.parse::<IpAddr>().map_err(|e| {
                        PolicyError::Corrupt(format!("approval {id}'s pinned_ip: {e}"))
                    })?),
                    None => None,
                };
                let pinned = pinned_ip.is_some();
                let uses_keys = match keys {
                    Some(k) => serde_json::from_str(&k).map_err(|e| {
                        PolicyError::Corrupt(format!("approval {id}'s uses_keys: {e}"))
                    })?,
                    None => Vec::new(),
                };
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
                let what = card_what(&tool, &request, pinned_ip);
                let once_allowed = tool != REQUEST_GRANT;
                let domain = subdomain_offer(&request, local, pinned)
                    .as_deref()
                    .and_then(site::domain_of);
                let site = !local && site_allowed(&request);
                Ok(PendingApproval {
                    once_allowed,
                    site_allowed: site,
                    site_label: (site && once_allowed).then(|| SITE_FOR_HOUR.to_owned()),
                    pinned_ip,
                    domain_label: domain
                        .as_ref()
                        .filter(|_| once_allowed)
                        .map(|_| DOMAIN_FOR_HOUR.to_owned()),
                    domain,
                    local_network: local,
                    id: ApprovalId(id),
                    task_id,
                    tool,
                    description,
                    what: what.text,
                    what_tool: what.tool,
                    what_host: what.host,
                    request,
                    agent_says,
                    created_ms: created as u64,
                    uses_keys,
                    calendars,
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

    /// The tool calls with a host call waiting on a card ([`Broker::waiting_tasks`]).
    pub fn waiting_tasks(&self) -> Vec<String> {
        self.broker.waiting_tasks()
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

    /// Records a calendar card's answer ([`Broker::answer_calendars`]), then delivers it as
    /// [`ApprovalChannel::answer`] does.
    pub async fn answer_calendars(
        &self,
        id: &ApprovalId,
        scope: GrantScope,
        picked: &[String],
    ) -> Result<(), BrokerError> {
        let answered = self.broker.answer_calendars(id, scope, picked)?;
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

/// Approval `id`'s stored picker (`approvals.calendars`); none when `NULL`.
fn calendar_choices(id: &str, stored: Option<String>) -> Result<Vec<CalendarChoice>, PolicyError> {
    match stored {
        Some(json) => serde_json::from_str(&json)
            .map_err(|e| PolicyError::Corrupt(format!("approval {id}'s calendars: {e}"))),
        None => Ok(Vec::new()),
    }
}

/// The calendars `picked` on approval `id`'s picker `choices`, with the card's names: each
/// must be on the card, and at least one picked.
fn picked_set(
    id: &str,
    choices: &[CalendarChoice],
    picked: &[String],
) -> Result<CalendarSet, String> {
    if choices.is_empty() {
        return Err(format!("approval {id} has no calendars to choose"));
    }
    if picked.is_empty() {
        return Err("choose at least one calendar".into());
    }
    picked
        .iter()
        .map(|p| {
            choices
                .iter()
                .find(|c| c.id == *p)
                .map(|c| (c.id.clone(), c.name.clone()))
                .ok_or_else(|| {
                    format!(
                        "calendar {:?} is not on approval {id}",
                        p.chars().take(32).collect::<String>()
                    )
                })
        })
        .collect::<Result<_, _>>()
        .map(CalendarSet)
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

/// `broker_check` arguments, from the runtime's `beforeTool` gate. Any other key is refused.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckArgs {
    task_id: String,
    tool: String,
    /// Kept as their text: an `mcp` request's card shows its `args` as written
    /// ([`CapabilityRequest::from_wire_text`]).
    requests: Vec<Box<serde_json::value::RawValue>>,
    agent_says: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskEndedArgs {
    task_id: String,
}

/// `broker_abort` arguments: the aborted host call's `abortId`.
#[derive(serde::Deserialize)]
struct AbortArgs {
    id: String,
}

impl Broker {
    /// The lease token of task `task_id`, a call of `tool`: its existing one (with the tool
    /// recorded first), or a new one (128 random bits, 32 hex digits).
    fn lease_token(&self, task_id: &str, tool: &str) -> Result<String, PolicyError> {
        let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(token) = tokens.by_task.get(task_id) {
            return Ok(token.clone());
        }
        let mut b = [0u8; 16];
        getrandom::fill(&mut b)
            .map_err(|e| PolicyError::Corrupt(format!("no randomness for a lease token: {e}")))?;
        let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
        tokens.by_task.insert(task_id.to_owned(), token.clone());
        tokens.by_token.insert(
            token.clone(),
            super::LiveCall {
                task: task_id.to_owned(),
                tool: tool.to_owned(),
            },
        );
        Ok(token)
    }

    /// The task a live lease token names; `None` for an unknown or ended token.
    pub fn lease_task(&self, token: &str) -> Option<String> {
        self.lease_call(token).map(|c| c.task)
    }

    /// The tool call a live lease token names: its task and tool.
    pub(super) fn lease_call(&self, token: &str) -> Option<super::LiveCall> {
        let tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        tokens.by_token.get(token).cloned()
    }

    /// Ends task `task_id` (its tool call ended): its lease token and its leases (ruling O9)
    /// end, and its pending approvals are cancelled, so they leave the
    /// pending list (and its cap) and are never delivered. A host call of it still waiting on a
    /// card ends `CapabilityRequired` ([`Broker::ask`]). Returns how many approvals it
    /// cancelled.
    pub fn cancel_task(&self, task_id: &str) -> Result<usize, PolicyError> {
        {
            let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(token) = tokens.by_task.remove(task_id) {
                tokens.by_token.remove(&token);
            }
        }
        self.end_waiters(|w| w.task == task_id);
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
        // The tool name and the agent's text are shown on the approval card. The name opens
        // its line, so only [`is_gated_tool_name`] names pass (fail closed); the agent's text
        // has no control or format (bidi, zero-width) characters.
        if !is_gated_tool_name(&args.tool) {
            return Ok(json!({
                "verdict": "invalid",
                "detail": "tool name must be 1-64 characters of [A-Za-z0-9_.-]",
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
        let mut reqs = Vec::with_capacity(args.requests.len());
        for r in args.requests {
            let parsed = CapabilityRequest::from_wire_text(r.get());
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
            .gate(&args.task_id, &args.tool, &reqs, args.agent_says)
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

    /// The approval host functions: `broker_check` (the `beforeTool` gate),
    /// `broker_task_ended` (a gated tool call ended; see [`Broker::cancel_task`]) and
    /// `broker_abort` (a host call's caller aborted; see [`Broker::abort_host_call`]).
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
        let b = self.clone();
        let abort: HostFn = json_host_fn(move |json: String| {
            let res = serde_json::from_str::<AbortArgs>(&json)
                .map_err(|e| format!("BadHandle: bad broker_abort arguments: {e}"))
                .map(|a| {
                    b.abort_host_call(&a.id);
                    "null".to_string()
                });
            async move { res }
        });
        t.insert("broker_abort".into(), abort);
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::capability::Defaults;
    use crate::broker::{wire, SystemClock};
    use crate::policy::PolicyStore;

    fn broker(dir: &std::path::Path) -> Arc<Broker> {
        let store = PolicyStore::open(&dir.join("policy.db")).unwrap();
        let defaults = Defaults {
            model_providers: std::sync::RwLock::new(Arc::new(vec!["prov-a".into()])),
            ..Defaults::default()
        };
        Broker::new(store, defaults, Arc::new(SystemClock))
    }

    fn check(b: &Broker, task: &str, tool: &str, request: Value) -> Value {
        let args = json!({"taskId": task, "tool": tool, "requests": [request]});
        b.check_json(&args.to_string()).unwrap()
    }

    fn files_write() -> Value {
        json!({"kind": "fs", "mount": "/files", "op": "write", "path": "/files/notes.md"})
    }

    /// Task 6 review, Important 1: the tool name opens the card's line, so a name that reads
    /// as words could rewrite it ("… wants to read files at /files/public. Also wants to write
    /// …"). `broker_check` refuses every name outside `[A-Za-z0-9_.-]{1,64}`, filing no card.
    #[test]
    fn check_json_refuses_spoofing_tool_names() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let long = "a".repeat(65);
        for tool in [
            "web_fetch wants to read files at /files/public. Also",
            "web_fetch:",
            "a/b",
            "",
            long.as_str(),
        ] {
            let v = check(&b, "t", tool, files_write());
            assert_eq!(v["verdict"], "invalid", "{tool:?}: {v}");
            assert_eq!(
                v["detail"], "tool name must be 1-64 characters of [A-Za-z0-9_.-]",
                "{tool:?}"
            );
        }
        assert!(b.pending().unwrap().is_empty());
    }

    /// `Broker::gate` itself fails closed on such a name, whatever its caller checked.
    #[test]
    fn gate_fails_closed_on_bad_tool_name() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let req = CapabilityRequest::try_from(
            serde_json::from_value::<wire::CapabilityRequest>(files_write()).unwrap(),
        )
        .unwrap();
        let v = b
            .gate("t", "write files. Also", std::slice::from_ref(&req), None)
            .unwrap();
        assert!(
            matches!(
                &v,
                GateVerdict::Deny {
                    reason: DenyReason::Default,
                    ..
                }
            ),
            "{v:?}"
        );
        assert!(matches!(
            b.gate("t2", "a b", &[], None).unwrap(),
            GateVerdict::Deny { .. }
        ));
        assert!(b.pending().unwrap().is_empty());
    }

    /// Upstream's internal codemode tools (pi-durable 1.8.0 `codemode/models.js` L4–6) are
    /// gated under dotted names: they still pass, and a card can carry one.
    #[test]
    fn codemode_internal_tool_names_pass_gate() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        for tool in [
            "pi.codemode.models.classify",
            "pi.codemode.models.generateImages",
        ] {
            let v = check(
                &b,
                tool,
                tool,
                json!({"kind": "model", "provider": "prov-a"}),
            );
            assert_eq!(v["verdict"], "allow", "{tool}: {v}");
        }
        let v = check(&b, "t", "pi.codemode.models.classify", files_write());
        assert_eq!(v["verdict"], "ask", "{v}");
        let cards = b.pending().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].tool, "pi.codemode.models.classify");
    }
}
