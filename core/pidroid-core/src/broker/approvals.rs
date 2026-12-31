//! Approvals: the `beforeTool` gate, answers from the trusted channel, and their delivery
//! (spec §7.3 "Approvals").

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use futures::future::BoxFuture;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::capability::{card_unsafe, Mode};
use super::card::{card_description, card_what, is_package_look_up};
use super::grants::{insert_grant, validate_spec, Leases};
use super::input::{self, Binding, InputDigest};
use super::path::{self, Match, ResourcePath, Root, Verb};
use super::request::Request;
use super::{
    item_path, items_request, site, Attribution, Broker, BrokerError, CardExtras, Covered,
    GrantScope, GrantSpec, HopPin, LiveCall, Picker, StoredPin, FOLDER_LEASE_MS, LEASE_MS,
};
use crate::asks;
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError};
use crate::runtime::{json_host_fn, HostFn, HostTable};
use crate::ui::conversation::{
    valid_conversation_id, visible_conversation_id, ROOT_CONVERSATION_ID,
};

/// At this many pending approvals, `gate` refuses instead of asking (Global Constraints).
const MAX_PENDING: i64 = 100;
/// The card shows `agent_says` cut after this many characters; it is stored whole.
pub(crate) const CARD_AGENT_SAYS_CHARS: usize = 500;
/// Whether `tool` may name a gated call: 1-64 characters of `[A-Za-z0-9_.-]`. The name opens
/// the approval card's line ("`<tool>` wants to …"), so it must not read as words (no spaces,
/// no punctuation that could end a sentence). It is the model providers' tool-name rule
/// (`^[a-zA-Z0-9_-]{1,64}$`, the Anthropic Messages API's `tools[].name`; the extension
/// manifest keeps exactly that, `ext::manifest::is_tool_name`) plus `.`: upstream's internal
/// codemode tools are gated under dotted names, `pi.codemode.models.classify` and
/// `pi.codemode.models.generateImages` (pi-durable 1.8.0 `dist/codemode/models.js` L4–6).
///
/// An extension run's pseudo-tool, `run:<ext>/<name>` with each part such a name
/// ([`crate::ui_runs`]), passes too; only a route Rust recorded gives a call one
/// ([`Broker::check_json`]).
pub(crate) fn is_gated_tool_name(tool: &str) -> bool {
    match tool
        .strip_prefix(crate::ui_runs::RUN_TOOL_PREFIX)
        .and_then(|rest| rest.split_once('/'))
    {
        Some((ext, name)) => is_plain_tool_name(ext) && is_plain_tool_name(name),
        None => is_plain_tool_name(tool),
    }
}

/// 1-64 characters of `[A-Za-z0-9_.-]` ([`is_gated_tool_name`]).
fn is_plain_tool_name(tool: &str) -> bool {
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
    pub request: Request,
    /// The card's line as a sentence ([`card_description`], Rust-owned text). A hop pinned to a device on the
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
    /// Rust's own lines about the request, stored when the card was filed; empty on most cards.
    pub note: Vec<String>,
    pub created_ms: u64,
    /// The thread root the call is attributed to: the conversation the user knows it by.
    pub thread: Option<String>,
    /// Whether `Allow(Once)` is an answer this card takes (false for [`REQUEST_GRANT`]); a UI
    /// hides the option when it is not.
    pub once_allowed: bool,
    /// Whether the scopes of one conversation ([`GrantScope::Conversation`] and
    /// [`GrantScope::OneHour`]) are offered: the call is attributed to a thread (design "Scopes
    /// per conversation"), the card is not a local-network hop (Once or Deny only), its request
    /// is not on a once-only source (share, preflight H17) and it is no [`REQUEST_GRANT`].
    /// [`Broker::answer`] refuses those scopes wherever this is false.
    pub conversation_allowed: bool,
    /// Whether [`GrantScope::Always`] is offered: not on a local-network hop, a once-only
    /// source or scheduled work (allowed in one conversation at a time).
    /// [`Broker::answer`] refuses an `Always` allow wherever this is false.
    pub always_allowed: bool,
    /// Whether [`ApprovalAnswer::AllowSite`] is an answer this card takes: the request is a
    /// page request (`read /net/…` with a URL) and not `local_network`.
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
    /// first saw it. Empty for every other request.
    pub uses_keys: Vec<String>,
    /// A request on a source with choices: the picker its card carries, stored when it was
    /// filed (design "The generic picker"), answered with [`Broker::answer_picked`] (or a plain
    /// Allow of its ticked items). `None` on every other card.
    pub picker: Option<Picker>,
    /// The address egress pinned the hop to, for a hop pinned to a device on the local network
    /// (`local_network` or not; stored on the approval): [`PendingApproval::what`] and the
    /// card's `url` name the host as `<host> (<pinned IP>)` (W3 C4). `None` otherwise.
    pub pinned_ip: Option<IpAddr>,
}

/// The built-in tool with which the agent asks for a capability. Its call does nothing but
/// ask, so a lease on it (`Allow(Once)`, ruling O9) would end unused with that call:
/// [`Broker::answer`] refuses it.
pub const REQUEST_GRANT: &str = "request_grant";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Allow(GrantScope),
    /// Allow a page request (`read /net/…` with a URL) for its whole site: mints `read` on its
    /// origin path (`/net/<scheme>/<host>/`, prefix) in `scope` (`Once`: a lease on the call).
    /// Refused ([`BrokerError::InvalidGrant`]) for any other request; `Once` on a
    /// [`REQUEST_GRANT`] card is [`BrokerError::OnceNotAllowed`], as for `Allow`.
    AllowSite(GrantScope),
    /// A page card with a [`PendingApproval::domain`]: mints `read` on the domain form of its
    /// registrable domain ([`path::net_domain`], prefix) in `scope` (`Once`: a lease on the
    /// call). [`BrokerError::InvalidGrant`] otherwise; `Once` on a [`REQUEST_GRANT`] card
    /// is [`BrokerError::OnceNotAllowed`], as for `Allow`.
    AllowSubdomains(GrantScope),
    /// An extension's own permission whose card has a wider scope ([`ExtCard::wider`]): allows
    /// that path and everything below it, in a lasting scope. [`BrokerError::InvalidGrant`] for
    /// `Once` and on any other card.
    ///
    /// [`ExtCard::wider`]: super::ExtCard::wider
    AllowWider(GrantScope),
    Deny(GrantScope),
    /// As [`ApprovalAnswer::AllowWider`], denied.
    DenyWider(GrantScope),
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

    /// The request a refusal's text (after `CapabilityDenied: ` or `CapabilityRequired: `)
    /// names, `<verb> <path>`: all of it past the deny reason [`DenyReason::text`] puts first
    /// (a path may hold spaces).
    pub fn refused_capability(what: &str) -> &str {
        [Self::Default, Self::Grant, Self::Answer]
            .iter()
            .find_map(|r| {
                what.strip_prefix(r.text())
                    .and_then(|x| x.strip_prefix(": "))
            })
            .unwrap_or(what)
    }
}

/// Whether `req` is a page request, which "Allow this site" can grant for its origin. Only a
/// `read` (`GET`, `HEAD`): a site grant covers every page, so a card that can change things
/// never offers it.
fn site_allowed(req: &Request) -> bool {
    req.path().root() == Root::Net && req.verb() == Verb::Read && req.url().is_some()
}

/// The one test (preflight P2) for "site and subdomains", shared by [`Broker::pending`] (the
/// card's `domain`) and [`Broker::answer`] (which refuses `AllowSubdomains` on `None`): the
/// registrable domain's origin and the domain-form path a subdomain grant for `req` is stored
/// under, when `req` is a page request ([`site_allowed`]), not a `local` hop, not `pinned` to a
/// LAN device, and its host has a registrable domain ([`site::subdomain_origin`]).
fn subdomain_offer(req: &Request, local: bool, pinned: bool) -> Option<(String, ResourcePath)> {
    if local || pinned || !site_allowed(req) {
        return None;
    }
    let url = url::Url::parse(req.url()?).ok()?;
    Some((site::subdomain_origin(&url)?, path::net_domain(&url)?))
}

/// The host of a `net` request's URL, for a local-network card.
fn local_host(req: &Request) -> Option<String> {
    Some(url::Url::parse(req.url()?).ok()?.host_str()?.to_owned())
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
    /// Refuse it: it is not the call that was approved or let run (its input changed).
    Changed,
}

/// Opens the `once` leases of tool call `task_id` that are not opened yet: their
/// [`LEASE_MS`] start at `now`.
fn open_task_leases(tx: &Connection, task_id: &str, now: u64) -> Result<(), PolicyError> {
    tx.execute(
        "UPDATE grants SET expires_ms = CASE match_kind WHEN 'files' THEN ?3 ELSE ?2 END \
         WHERE scope = 'once' AND expires_ms IS NULL AND consumed = 0 \
         AND approval IN (SELECT id FROM approvals WHERE task_id = ?1)",
        params![
            task_id,
            (now + LEASE_MS) as i64,
            (now + FOLDER_LEASE_MS) as i64
        ],
    )?;
    Ok(())
}

/// How many approvals wait for the user.
fn pending_count(tx: &Connection) -> Result<i64, PolicyError> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM asks WHERE kind = 'approval' AND state = 'waiting'",
        [],
        |r| r.get(0),
    )?)
}

/// Files the approval of attempt `attempt` of tool call `task_id` (of `tool`) for `req`,
/// storing `pin` (whether it is a local-network card, and the address it connects to),
/// `uses_keys` ([`PendingApproval::uses_keys`]), the conversation and thread `at` the call
/// is attributed to (an answer "This conversation" mints for that thread), and a picker card's
/// `picker` (`approvals.choices`, its elicitation schema, and `approvals.covered`).
#[allow(clippy::too_many_arguments)]
fn insert_approval(
    tx: &Transaction<'_>,
    task_id: &str,
    tool: &str,
    req: &Request,
    attempt: i64,
    pin: Option<HopPin>,
    agent_says: Option<&str>,
    uses_keys: &[String],
    at: &Attribution,
    picker: Option<&Picker>,
    note: &[String],
    input: Option<InputDigest>,
    now: u64,
) -> Result<ApprovalId, PolicyError> {
    let rj = req.to_json();
    let id = approval_id(task_id, &rj, attempt);
    let uses_keys = (!uses_keys.is_empty()).then(|| json!(uses_keys).to_string());
    let choices = picker.map(|p| p.schema.to_string());
    let covered = picker.map(|p| json!(p.covered).to_string());
    let note = (!note.is_empty()).then(|| json!(note).to_string());
    tx.execute(
        "INSERT INTO approvals(id, task_id, tool, request_json, attempt, \
         created_ms, agent_says, local_network, pinned_ip, uses_keys, conversation, thread, \
         choices, covered, input_digest, note) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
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
            at.conversation,
            at.thread,
            choices,
            covered,
            input,
            note,
        ],
    )?;
    asks::asked(
        tx,
        asks::New {
            kind: asks::Kind::Approval,
            id: &id.0,
            task: Some(task_id),
            conversation: at.conversation.as_deref(),
            created_ms: Some(now as i64),
            surface: None,
        },
    )?;
    check_asks(tx, task_id)?;
    Ok(id)
}

/// Stores the user's answer to approval `id`, which waits.
fn store_answer(
    tx: &Transaction<'_>,
    id: &ApprovalId,
    task_id: &str,
    decision: &str,
    scope: GrantScope,
    now: u64,
) -> Result<(), PolicyError> {
    tx.execute(
        "UPDATE approvals SET answer = ?2, scope = ?3, answered_ms = ?4 WHERE id = ?1",
        params![id.0, decision, scope.as_str(), now as i64],
    )?;
    if let Err(why) = asks::answered(tx, asks::Kind::Approval, &id.0, None)? {
        return Err(PolicyError::Corrupt(format!(
            "approval {} is unanswered, but {why:?}",
            id.0
        )));
    }
    check_asks(tx, task_id)
}

/// Which waiting approvals [`cancel_waiting`] cancels.
#[derive(Clone, Copy)]
pub(super) enum Cancel<'a> {
    /// Those of a tool call or run.
    Task(&'a str),
    One(&'a ApprovalId),
}

/// Cancels the approvals `which` names that wait for the user, and ends their asks: an answer can no longer come. How
/// many it cancelled.
pub(super) fn cancel_waiting(
    tx: &Transaction<'_>,
    which: Cancel<'_>,
    now: u64,
) -> Result<usize, PolicyError> {
    let (column, value) = match which {
        Cancel::Task(task) => ("task_id", task),
        Cancel::One(id) => ("id", id.0.as_str()),
    };
    let cancelled = tx
        .prepare_cached(&format!(
            "UPDATE approvals SET answer = 'cancelled', answered_ms = ?2 \
             WHERE {column} = ?1 AND answer IS NULL RETURNING id, task_id"
        ))?
        .query_map(params![value, now as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, _) in &cancelled {
        asks::ended(tx, asks::Kind::Approval, id)?;
    }
    // Checked once every ask is ended: until then a task's other approvals disagree with theirs.
    let tasks: BTreeSet<&str> = cancelled.iter().map(|(_, task)| task.as_str()).collect();
    for task_id in tasks {
        check_asks(tx, task_id)?;
    }
    Ok(cancelled.len())
}

/// Debug builds: that the approvals of `task_id` without an answer are those that wait (`approvals.answer` overlaps with
/// `asks.state`).
fn check_asks(tx: &Connection, task_id: &str) -> Result<(), PolicyError> {
    if cfg!(debug_assertions) {
        let apart: Option<String> = tx
            .query_row(
                "SELECT a.id FROM approvals a WHERE a.task_id = ?1 AND (a.answer IS NULL) <> \
                 EXISTS(SELECT 1 FROM asks WHERE kind = 'approval' AND asks.id = a.id AND state = 'waiting')",
                [task_id],
                |r| r.get(0),
            )
            .optional()?;
        debug_assert_eq!(apart, None, "an approval's answer and its ask disagree");
    }
    Ok(())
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
    /// A request on a source with choices still asks after this call's picker card for it was
    /// answered allow, and none of the items it names is covered: `none_allowed` with them.
    NoneAllowed(Vec<String>),
}

/// What the gate's choices call found for one request ([`Broker::gate_pickers`]).
pub(crate) enum GatePick {
    /// No choices call: not a request on a source with choices that would file a new card.
    None,
    /// The picker its new card carries.
    Card(Picker),
    /// A request whose `askArg` is `true` with no listed item left to pick (P7): it runs on
    /// the covered items with no card.
    Covered,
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
        request: Request,
        denied: Option<DenyReason>,
    },
    Asked {
        first: ApprovalId,
        created: Vec<(ApprovalId, Request)>,
    },
    /// The input is not the one the call is bound to ([`Binding::Changed`]).
    Changed,
    /// Nor is it, and the user denied the call ([`Binding::Denied`]).
    ChangedAfterDeny,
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
    /// `conversation` is the conversation the call runs in and `thread` its thread root, as
    /// the runtime reported them (design "Conversation attribution"; `None` for no
    /// conversation, P10, checked by `broker_check`): the call's `conversation` grants are
    /// those of `thread`, its cards and audit rows store both, and the lease token it returns
    /// carries both, so every host call presenting it is attributed to `thread`. A token
    /// already live for the task keeps the ids it was minted with.
    pub fn gate(
        &self,
        task_id: &str,
        conversation: Option<&str>,
        thread: Option<&str>,
        tool: &str,
        reqs: &[Request],
        agent_says: Option<String>,
    ) -> Result<GateVerdict, PolicyError> {
        self.gate_with(
            task_id,
            conversation,
            thread,
            tool,
            reqs,
            agent_says,
            &[],
            None,
            None,
        )
    }

    /// [`Broker::gate`] with the digest of the call's `input` ([`super::input`]: a call whose
    /// input changed is refused, or has its unanswered cards replaced) and the pickers `broker_check` listed for its requests
    /// ([`Broker::gate_pickers`]): `pickers[i]` is what the choices call found for `reqs[i]`. A
    /// request on a source with choices that would ask with no picker is refused `Required` (a
    /// card without its picker could not be answered), unless its choices call found every
    /// listed item covered for an `askArg` request ([`GatePick::Covered`], P7): it runs. One
    /// whose earlier pick left none of its items is denied by default. `resolved_at` is [`Broker::forgets`] as it was
    /// before the requests' extension was looked up or its run bound: a request for an extension's own permission is denied if
    /// it has changed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn gate_with(
        &self,
        task_id: &str,
        conversation: Option<&str>,
        thread: Option<&str>,
        tool: &str,
        reqs: &[Request],
        agent_says: Option<String>,
        pickers: &[GatePick],
        input: Option<InputDigest>,
        resolved_at: Option<u64>,
    ) -> Result<GateVerdict, PolicyError> {
        let at = Attribution {
            conversation: conversation.map(str::to_owned),
            thread: thread.map(str::to_owned),
        };
        // Fails closed on a name the card could not show as a name ([`is_gated_tool_name`]),
        // whoever called: no call runs and no card is filed under it.
        if !is_gated_tool_name(tool) {
            return Ok(GateVerdict::Deny {
                capability: reqs.first().map(Request::to_string).unwrap_or_default(),
                reason: DenyReason::Default,
            });
        }
        // A live call reporting the input it is bound to, with nothing to ask: no database.
        if let Some(lease) = input
            .filter(|_| reqs.is_empty())
            .and_then(|digest| self.bound_lease(task_id, digest))
        {
            return Ok(GateVerdict::Allow { lease });
        }
        let now = self.clock.now_ms();
        let mut rebound = false;
        let outcome = self.policy.with_tx(|tx| {
            // Read under the store's lock, which listing the waiting cards takes too.
            if resolved_at.is_some_and(|at| at != self.forgets.load(Ordering::SeqCst)) {
                if let Some(request) = reqs.iter().find(|r| r.path().ext_owner().is_some()) {
                    return Ok(Outcome::Refused {
                        request: request.clone(),
                        denied: Some(DenyReason::Default),
                    });
                }
            }
            match self.bind_input(tx, task_id, input)? {
                Binding::Ok { cancelled } => rebound = cancelled,
                Binding::Changed => return Ok(Outcome::Changed),
                Binding::Denied => return Ok(Outcome::ChangedAfterDeny),
            }
            // The requests that ask: an existing pending approval, or the attempt to create.
            let mut plans: Vec<(&Request, Planned, Option<&Picker>)> = Vec::new();
            for (i, req) in reqs.iter().enumerate() {
                let plan = self.plan_request(tx, task_id, req, None, thread)?;
                let pick = pickers.get(i).unwrap_or(&GatePick::None);
                let picker = match pick {
                    GatePick::Card(p) => Some(p),
                    GatePick::None | GatePick::Covered => None,
                };
                match plan {
                    Planned::Runs => {}
                    Planned::New { .. } if matches!(pick, GatePick::Covered) => {}
                    Planned::Denied(reason) => {
                        return Ok(Outcome::Refused {
                            request: req.clone(),
                            denied: Some(reason),
                        })
                    }
                    Planned::NoneAllowed(_) => {
                        return Ok(Outcome::Refused {
                            request: req.clone(),
                            denied: Some(DenyReason::Default),
                        })
                    }
                    Planned::New { .. } if picker.is_none() && items_request(req).is_some() => {
                        return Ok(Outcome::Refused {
                            request: req.clone(),
                            denied: None,
                        })
                    }
                    plan => plans.push((req, plan, picker)),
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
            for (req, plan, picker) in plans {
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
                            &at,
                            picker,
                            &[],
                            self.input_digest(task_id),
                            now,
                        )?;
                        created.push((id.clone(), req.clone()));
                        id
                    }
                    Planned::Runs | Planned::Denied(_) | Planned::NoneAllowed(_) => {
                        unreachable!("not kept")
                    }
                };
                ids.push(id);
            }
            Ok(Outcome::Asked {
                first: ids.swap_remove(0),
                created,
            })
        })?;
        if rebound {
            self.changed();
        }
        Ok(match outcome {
            Outcome::Runs => {
                self.release_input(task_id);
                self.remember_stand_ins(task_id, reqs);
                GateVerdict::Allow {
                    lease: self.lease_token(task_id, tool, &at)?,
                }
            }
            Outcome::Changed => {
                self.policy.record(AuditEvent {
                    ext: None,
                    kind: AuditKind::CapabilityDenied {
                        verb: Verb::Call.as_str().into(),
                        path: format!("changed call of {tool}"),
                        conversation: at.conversation,
                        thread: at.thread,
                    },
                });
                GateVerdict::Changed
            }
            Outcome::ChangedAfterDeny => GateVerdict::Deny {
                capability: tool.to_owned(),
                reason: DenyReason::Answer,
            },
            Outcome::Refused { request, denied } => {
                self.refused(&request, denied.is_some(), None, false, at);
                let capability = request.to_string();
                match denied {
                    Some(reason) => GateVerdict::Deny { capability, reason },
                    None => GateVerdict::Required { capability },
                }
            }
            Outcome::Asked { first, created } => {
                self.filed(created, None, at);
                GateVerdict::Ask { approval_id: first }
            }
        })
    }

    /// After a commit that filed `created` approvals: the approval list changed, and each is
    /// audited as `ApprovalRequested`, under extension `ext` when an extension's host call filed
    /// it, with the conversation and thread `at` its call is attributed to.
    pub(super) fn filed(
        &self,
        created: Vec<(ApprovalId, Request)>,
        ext: Option<&str>,
        at: Attribution,
    ) {
        if created.is_empty() {
            return;
        }
        self.changed();
        for (id, req) in created {
            self.policy.record(AuditEvent {
                ext: ext.map(str::to_owned),
                kind: AuditKind::ApprovalRequested {
                    id: id.0,
                    verb: req.verb().as_str().into(),
                    path: req.target().to_string(),
                    conversation: at.conversation.clone(),
                    thread: at.thread.clone(),
                },
            });
        }
    }

    /// What denies request `req` of tool call `call` now, if anything (a deny grant, the
    /// default, or a deny answer to this task's approval for it), as [`Broker::file_approval`]
    /// would find, filing nothing.
    pub(super) fn denied_now(
        &self,
        tx: &Transaction<'_>,
        call: &LiveCall,
        req: &Request,
        pin: Option<HopPin>,
    ) -> Result<Option<DenyReason>, PolicyError> {
        Ok(
            match self.plan_request(tx, &call.task, req, pin, call.thread.as_deref())? {
                Planned::Denied(reason) => Some(reason),
                _ => None,
            },
        )
    }

    /// Plans request `req` of tool call `task_id`, attributed to `thread`, in `tx`. `pin` is
    /// the hop's pin as egress found it; `None` takes the call's own ([`Broker::hop_pin`]:
    /// stored on this task's approval for `req`).
    fn plan_request(
        &self,
        tx: &Transaction<'_>,
        task_id: &str,
        req: &Request,
        pin: Option<HopPin>,
        thread: Option<&str>,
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
        match self.evaluate(tx, req, leases, thread, pin.is_some())? {
            (Mode::Allow, _) if !local => return Ok(Planned::Runs),
            (Mode::Deny, None) => return Ok(Planned::Denied(DenyReason::Default)),
            (Mode::Deny, Some(g)) if g.is_lease() => {
                return Ok(Planned::Denied(DenyReason::Answer))
            }
            (Mode::Deny, Some(_)) => return Ok(Planned::Denied(DenyReason::Grant)),
            _ => {}
        }
        let newest: Option<(String, i64, Option<String>, bool, bool)> = tx
            .query_row(
                "SELECT id, attempt, answer, local_network, choices IS NOT NULL FROM approvals \
                 WHERE task_id = ?1 AND request_json = ?2 \
                 ORDER BY attempt DESC LIMIT 1",
                params![task_id, req.to_json()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        // A deny answer to this task's approval holds for nested calls too.
        if matches!(&newest, Some((_, _, Some(a), _, _)) if a == "deny") {
            return Ok(Planned::Denied(DenyReason::Answer));
        }
        // After a pick on this call's picker card for it, a request that still asks (it names
        // an item the pick left out) runs on the items it names that are covered now, never
        // on a second card (design "What an answer mints": a partial pick).
        if matches!(&newest, Some((_, _, Some(a), _, true)) if a == "allow") {
            let covered = self.covered_in(tx, req, leases, thread)?;
            return Ok(if covered.is_empty() {
                Planned::NoneAllowed(items_request(req).and_then(|i| i.named).unwrap_or_default())
            } else {
                Planned::Runs
            });
        }
        // A local hop runs on its own card's `Allow(Once)` while that lease lives.
        if let Some((id, _, Some(_), true, _)) = &newest {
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
            Some((id, _, None, _, _)) => Planned::Existing(ApprovalId(id)),
            Some((_, attempt, Some(_), _, _)) => Planned::New {
                attempt: attempt + 1,
                pin,
            },
        })
    }

    /// One request `req` of live tool call `call` that needs the user, in `tx`:
    /// the gate's per-request planning and insert, for a host call that asks while its call
    /// runs ([`Broker::ask`], the VFS).
    /// - [`Filed::Runs`] when it is allowed now, counting the call's unopened leases too (an
    ///   answer given while PiDroid was stopped); those leases are opened, as the gate opens
    ///   them when a call runs.
    /// - [`Filed::Denied`] for a deny (default, grant, or an answer to this task's approval).
    /// - [`Filed::Pending`] with this task's pending approval for exactly `req`, or a new one
    ///   (attempt after the newest answered one), which stores `pin` (the local-network card
    ///   for a local hop) and the call's conversation and thread.
    /// - [`Filed::Full`] when a new one would pass [`MAX_PENDING`].
    ///
    /// `extras` is what a new approval's card shows besides its request (a picker). A request
    /// whose earlier pick left none of its items is [`Filed::Denied`] by default
    /// ([`Broker::authorize_items`] finds that case first).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn file_approval(
        &self,
        tx: &Transaction<'_>,
        call: &LiveCall,
        req: &Request,
        pin: Option<HopPin>,
        agent_says: Option<&str>,
        extras: &CardExtras,
    ) -> Result<Filed, PolicyError> {
        let now = self.clock.now_ms();
        let task_id = call.task.as_str();
        Ok(
            match self.plan_request(tx, task_id, req, pin, call.thread.as_deref())? {
                Planned::Runs => {
                    open_task_leases(tx, task_id, now)?;
                    Filed::Runs
                }
                Planned::Denied(reason) => Filed::Denied(reason),
                Planned::NoneAllowed(_) => Filed::Denied(DenyReason::Default),
                Planned::Existing(id) => Filed::Pending { id, created: false },
                Planned::New { .. } if pending_count(tx)? + 1 > MAX_PENDING => Filed::Full,
                Planned::New { attempt, pin } => Filed::Pending {
                    id: insert_approval(
                        tx,
                        task_id,
                        &call.tool,
                        req,
                        attempt,
                        pin,
                        agent_says,
                        &self.uses_keys(req),
                        &call.attribution(),
                        extras.choices.as_ref(),
                        &extras.note,
                        self.input_digest(task_id),
                        now,
                    )?,
                    created: true,
                },
            },
        )
    }

    /// Records the user's answer and mints its grant (the plan's "Answers mint" table):
    /// - `Allow(Once)`: a lease on the approval's task (unopened until its gate lets the call
    ///   run, ruling O9), exact on the request's target, pinned to its arguments' text.
    /// - `Allow` in a lasting scope: the target, exact, for `fs` and `net`; an `http(s)` link's
    ///   origin (`call /device/open/<scheme>/<host>/`, prefix) and any other link exactly; the
    ///   path itself for every other root; on a [`REQUEST_GRANT`] card, the path asked for.
    ///   A source that is Once only (share) refuses it.
    /// - [`ApprovalAnswer::AllowSite`]: `read` on the origin path, prefix;
    ///   [`ApprovalAnswer::AllowSubdomains`]: `read` on the domain form ([`subdomain_offer`]).
    /// - `Deny`: a deny at the target's family root in that scope (`Once`: a lease, P12); on a
    ///   scheduled agent run's card, at the target itself, `/schedules/<conversationId>/run`; on
    ///   an extension's own path, that path exactly, as its `Allow` is.
    /// - [`ApprovalAnswer::AllowWider`] and [`ApprovalAnswer::DenyWider`]: the card's wider
    ///   path, prefix.
    ///
    /// A `conversation` grant carries the approval's thread; an approval with none refuses it.
    ///
    /// On a picker card (design "What an answer mints", P27, B34, preflight H20) an `Allow`
    /// takes the schema's ticked items, as [`Broker::answer_picked`] does with the user's pick;
    /// a site answer is refused; a `Deny` in any scope is a deny lease at the family root for
    /// the call, so it never removes an item's grant (revoking is Settings' alone).
    pub fn answer(&self, id: &ApprovalId, answer: ApprovalAnswer) -> Result<Answered, BrokerError> {
        self.answer_card(id, answer, None)
    }

    /// The user's pick on picker card `id`: allows items `ids` in `scope`, each its own grant
    /// `read <itemPath>` by prefix with the item's label (`Once`: a lease per item on the call,
    /// with no arguments pin, P27). Refused ([`BrokerError::InvalidGrant`]) on a card without a
    /// picker, for no item or more than the schema's `maxItems`, and for an id the schema does
    /// not offer, a covered one included (B34: a covered item never gets a second grant).
    /// Audited with the number of items picked.
    pub fn answer_picked(
        &self,
        id: &ApprovalId,
        scope: GrantScope,
        ids: &[String],
    ) -> Result<Answered, BrokerError> {
        self.answer_card(id, ApprovalAnswer::Allow(scope), Some(ids))
    }

    /// [`Broker::answer`], or with `picked` [`Broker::answer_picked`].
    fn answer_card(
        &self,
        id: &ApprovalId,
        answer: ApprovalAnswer,
        picked: Option<&[String]>,
    ) -> Result<Answered, BrokerError> {
        let now = self.clock.now_ms();
        let (allow, site, subdomains, scope) = match answer {
            ApprovalAnswer::Allow(s) | ApprovalAnswer::AllowWider(s) => (true, false, false, s),
            ApprovalAnswer::AllowSite(s) => (true, true, false, s),
            ApprovalAnswer::AllowSubdomains(s) => (true, true, true, s),
            ApprovalAnswer::Deny(s) | ApprovalAnswer::DenyWider(s) => (false, false, false, s),
        };
        let widened = matches!(
            answer,
            ApprovalAnswer::AllowWider(_) | ApprovalAnswer::DenyWider(_)
        );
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
                Option<String>,
                Option<String>,
            );
            let row: Option<Row> = tx
                .query_row(
                    "SELECT task_id, tool, request_json, answer, local_network, \
                     pinned_ip IS NOT NULL, thread, choices, covered FROM approvals WHERE id = ?1",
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
                            r.get(7)?,
                            r.get(8)?,
                        ))
                    },
                )
                .optional()?;
            let Some((task_id, tool, rj, previous, local, pinned, thread, choices, covered)) = row
            else {
                return Ok(Err(BrokerError::UnknownApproval(id.0.clone())));
            };
            let picker = stored_picker(&id.0, choices, covered)?;
            if picked.is_some() && picker.is_none() {
                return Ok(Err(BrokerError::InvalidGrant(format!(
                    "approval {} has no items to choose",
                    id.0
                ))));
            }
            // H20: a picker's Deny is a deny lease for the call whatever the scope, so one
            // hurried Deny never removes the items the user allowed.
            let scope = if picker.is_some() && !allow {
                GrantScope::Once
            } else {
                scope
            };
            if previous.is_some() {
                return Ok(Err(BrokerError::AlreadyAnswered(id.0.clone())));
            }
            if allow && scope == GrantScope::Once && tool == REQUEST_GRANT {
                return Ok(Err(BrokerError::OnceNotAllowed(id.0.clone())));
            }
            let request = stored_request(&id.0, &rj)?;
            // The button the answer came from, for the audit row (a site answer and a page
            // answer told apart).
            let button = match answer {
                ApprovalAnswer::Deny(_) => "deny",
                ApprovalAnswer::AllowSite(_) => "site",
                ApprovalAnswer::AllowSubdomains(_) => "domain",
                ApprovalAnswer::AllowWider(_) | ApprovalAnswer::DenyWider(_) => "wider",
                ApprovalAnswer::Allow(_) if local => "once",
                ApprovalAnswer::Allow(_) if site_allowed(&request) => "page",
                ApprovalAnswer::Allow(_) => "allow",
            };
            let card = request.card();
            let wider = card
                .as_ref()
                .and_then(|c| c.wider.as_ref())
                .filter(|_| widened);
            if widened && (wider.is_none() || scope == GrantScope::Once) {
                return Ok(Err(BrokerError::InvalidGrant(format!(
                    "approval {} has no wider scope for this answer",
                    id.0
                ))));
            }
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
            if scope.in_conversation() && thread.is_none() {
                return Ok(Err(BrokerError::InvalidGrant(
                    "this card is not part of a conversation: allow it once or always.".into(),
                )));
            }
            if scope.in_conversation() && tool == REQUEST_GRANT {
                return Ok(Err(BrokerError::InvalidGrant(
                    "request_grant asks for hooks and background tasks, which no \
                     conversation covers: allow it always."
                        .into(),
                )));
            }
            // A once-only card never offers it (preflight H17): refused as its lasting allow is.
            // Every card but a local-network one takes a Deny "Always".
            let lasting_deny = !allow && scope == GrantScope::Always;
            if scope != GrantScope::Once && !lasting_offered(&request) && !lasting_deny {
                return Ok(Err(BrokerError::InvalidGrant(format!(
                    "{} is allowed once at a time: allow it once",
                    request.target().family_root()
                ))));
            }
            if allow && scope == GrantScope::Always && !always_offered(&request) {
                return Ok(Err(BrokerError::InvalidGrant(
                    "scheduling work is allowed in one conversation at a time".into(),
                )));
            }
            if let (Some(picker), true) = (&picker, allow) {
                if subdomains {
                    return Ok(Err(BrokerError::InvalidGrant(format!(
                        "approval {} cannot be allowed for its site and subdomains",
                        id.0
                    ))));
                }
                let ids: Vec<String> = match picked {
                    Some(ids) => ids.to_vec(),
                    None => picker.ticked().into_iter().map(str::to_owned).collect(),
                };
                let specs = match picked_specs(&id.0, &request, picker, &ids, scope, &thread) {
                    Ok(specs) => specs,
                    Err(e) => return Ok(Err(e)),
                };
                store_answer(tx, id, &task_id, decision, scope, now)?;
                for spec in &specs {
                    insert_grant(tx, spec, None, now, Some(id))?;
                }
                return Ok(Ok((
                    Answered {
                        id: id.clone(),
                        task_id,
                        allow,
                    },
                    "allow",
                    scope,
                    Some(specs.len()),
                )));
            }
            let target = request.target();
            let (path, matching) = if let Some(wider) = wider {
                (wider.path.clone(), Match::Prefix)
            } else if card.is_some() {
                // An answer on an extension's own path is of that path alone, a deny too; any
                // other deny is of the whole family (the site, on a network).
                (target.clone(), Match::Exact)
            } else if !allow {
                (deny_path(target), Match::Prefix)
            } else if subdomains {
                match subdomain_offer(&request, local, pinned) {
                    Some((_, domain)) => (domain, Match::Prefix),
                    None => {
                        return Ok(Err(BrokerError::InvalidGrant(format!(
                            "approval {} cannot be allowed for its site and subdomains",
                            id.0
                        ))))
                    }
                }
            } else if site {
                (target.family_root(), Match::Prefix)
            } else if request.is_folder() {
                (target.clone(), Match::Files)
            } else if scope == GrantScope::Once {
                (target.clone(), Match::Exact)
            } else {
                match lasting_grant(&request, tool == REQUEST_GRANT) {
                    Ok(g) => g,
                    Err(why) => {
                        return Ok(Err(BrokerError::InvalidGrant(format!(
                            "approval {}: {why}",
                            id.0
                        ))))
                    }
                }
            };
            let spec = GrantSpec {
                verb: request.verb(),
                path,
                matching,
                // The extension's line for it, which Settings shows.
                label: card
                    .as_ref()
                    .filter(|_| scope != GrantScope::Once)
                    .map(|c| wider.map_or(&c.listed, |w| &w.listed).clone()),
                mode: if allow { Mode::Allow } else { Mode::Deny },
                scope,
                conversation: scope.in_conversation().then(|| thread.clone()).flatten(),
            };
            if scope != GrantScope::Once {
                if let Err(e) = validate_spec(&spec) {
                    return Ok(Err(e));
                }
            }
            // An exact Once allow is pinned to the card's arguments (B1), and so is a lasting one of the package
            // look-up, whose path is also the registry's root page.
            // A folder lease answers for the files below, whose requests have no arguments.
            let pinned = scope == GrantScope::Once
                || (matching == Match::Exact && is_package_look_up(&request));
            let pin =
                (allow && !site && pinned && !request.is_folder()).then(|| request.args_text());
            store_answer(tx, id, &task_id, decision, scope, now)?;
            insert_grant(tx, &spec, pin, now, Some(id))?;
            Ok(Ok((
                Answered {
                    id: id.clone(),
                    task_id,
                    allow,
                },
                button,
                scope,
                None,
            )))
        })??;
        let (answered, button, scope, picked) = answered;
        self.changed();
        self.answered(id);
        self.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::ApprovalAnswered {
                id: id.0.clone(),
                decision: decision.into(),
                scope: scope.as_str().into(),
                answer: button.into(),
                picked,
            },
        });
        Ok(answered)
    }
    /// Unanswered approvals, oldest first.
    pub fn pending(&self) -> Result<Vec<PendingApproval>, PolicyError> {
        self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT id, task_id, tool, request_json, agent_says, created_ms, local_network, \
                 pinned_ip, uses_keys, thread, choices, covered, note FROM approvals \
                 WHERE id IN (SELECT id FROM asks WHERE kind = 'approval' AND state = 'waiting') \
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
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, Option<String>>(11)?,
                    r.get::<_, Option<String>>(12)?,
                ))
            })?;
            rows.map(|row| {
                let (
                    id,
                    task_id,
                    tool,
                    rj,
                    agent_says,
                    created,
                    local,
                    pinned_ip,
                    keys,
                    thread,
                    choices,
                    covered,
                    note,
                ) = row?;
                let request = stored_request(&id, &rj)?;
                let picker = stored_picker(&id, choices, covered)?;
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
                let note = match note {
                    Some(n) => serde_json::from_str(&n)
                        .map_err(|e| PolicyError::Corrupt(format!("approval {id}'s note: {e}")))?,
                    None => Vec::new(),
                };
                // The sentence names a pinned device even where the card keeps its page and site
                // options (a same-origin hop inside a pinned device, not `local_network`), so
                // the user sees the address is on the LAN before granting the site.
                let description = match local_host(&request).filter(|_| local || pinned) {
                    Some(host) => format!(
                        "This redirect goes to a device on your local network ({host}). {}",
                        card_description(&request, None)
                    ),
                    None => card_description(&request, None),
                };
                let what = card_what(&tool, &request, pinned_ip);
                let once_allowed = tool != REQUEST_GRANT;
                let domain = subdomain_offer(&request, local, pinned)
                    .and_then(|(origin, _)| site::domain_of(&origin));
                let site = !local && site_allowed(&request);
                let threaded = thread.is_some();
                Ok(PendingApproval {
                    thread,
                    // Not on a `request_grant` card: it asks for hooks and background tasks,
                    // which no `conversation` grant covers (final review M4), as it takes no
                    // Once.
                    conversation_allowed: threaded
                        && !local
                        && lasting_offered(&request)
                        && tool != REQUEST_GRANT,
                    always_allowed: !local && lasting_offered(&request) && always_offered(&request),
                    once_allowed,
                    site_allowed: site,
                    pinned_ip,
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
                    note,
                    created_ms: created as u64,
                    uses_keys,
                    picker,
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
                 WHERE id IN (SELECT id FROM asks WHERE kind = 'approval' AND state = 'answered') \
                 ORDER BY answered_ms, rowid",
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

    /// The answer to `id` was delivered: its ask ends. An unknown or unanswered approval is refused.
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
                    asks::ended(tx, asks::Kind::Approval, &id.0)?;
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

    /// Records a picker card's pick ([`Broker::answer_picked`]), then delivers it as
    /// [`ApprovalChannel::answer`] does.
    pub async fn answer_picked(
        &self,
        id: &ApprovalId,
        scope: GrantScope,
        ids: &[String],
    ) -> Result<(), BrokerError> {
        let answered = self.broker.answer_picked(id, scope, ids)?;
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

/// The request approval `id` stored, as JSON `rj`.
fn stored_request(id: &str, rj: &str) -> Result<Request, PolicyError> {
    Request::from_json(rj)
        .map_err(|e| PolicyError::Corrupt(format!("approval {id}'s request: {e}")))
}

/// Approval `id`'s stored picker (`approvals.choices`, the elicitation schema, and
/// `approvals.covered`); `None` for a card without one.
fn stored_picker(
    id: &str,
    choices: Option<String>,
    covered: Option<String>,
) -> Result<Option<Picker>, PolicyError> {
    let Some(choices) = choices else {
        return Ok(None);
    };
    let corrupt = |what: &str, e: serde_json::Error| {
        PolicyError::Corrupt(format!("approval {id}'s {what}: {e}"))
    };
    let schema: Value = serde_json::from_str(&choices).map_err(|e| corrupt("choices", e))?;
    let covered: Vec<Covered> = match covered {
        Some(c) => serde_json::from_str(&c).map_err(|e| corrupt("covered", e))?,
        None => Vec::new(),
    };
    let title = schema
        .pointer("/properties/items/title")
        .and_then(Value::as_str)
        .ok_or_else(|| PolicyError::Corrupt(format!("approval {id}'s choices have no title")))?
        .to_owned();
    Ok(Some(Picker {
        title,
        schema,
        covered,
    }))
}

/// The grants a pick of `ids` on approval `id`'s `picker` mints for `req`, one per item: `read
/// <itemPath>` by prefix, allowed in `scope` (a `conversation` grant of `thread`), labelled with
/// the item's label (B21). Each id must be offered by the schema (so not covered, B34), at
/// least one and at most `maxItems`, none twice.
fn picked_specs(
    id: &str,
    req: &Request,
    picker: &Picker,
    ids: &[String],
    scope: GrantScope,
    thread: &Option<String>,
) -> Result<Vec<GrantSpec>, BrokerError> {
    let invalid = |why: String| BrokerError::InvalidGrant(why);
    if ids.is_empty() {
        return Err(invalid("choose at least one item".into()));
    }
    let max = picker.max_pick();
    if ids.len() > max {
        return Err(invalid(format!("choose at most {max} items")));
    }
    let src = items_request(req)
        .map(|i| i.src)
        .ok_or_else(|| invalid(format!("approval {id} is not for items of a source")))?;
    let mut specs = Vec::with_capacity(ids.len());
    for (n, item) in ids.iter().enumerate() {
        let shown = item.chars().take(32).collect::<String>();
        if ids[..n].contains(item) {
            return Err(invalid(format!("item {shown:?} is picked twice")));
        }
        if picker.covered.iter().any(|c| c.id == *item) {
            return Err(invalid(format!(
                "item {shown:?} is already allowed; to change its access, use Settings → \
                 Permissions"
            )));
        }
        let (Some((_, label)), Some(path)) = (picker.option(item), item_path(src, item)) else {
            return Err(invalid(format!("item {shown:?} is not on approval {id}")));
        };
        let spec = GrantSpec {
            verb: req.verb(),
            path,
            matching: Match::Prefix,
            mode: Mode::Allow,
            scope,
            conversation: scope.in_conversation().then(|| thread.clone()).flatten(),
            label: Some(label),
        };
        if scope != GrantScope::Once {
            validate_spec(&spec)?;
        }
        specs.push(spec);
    }
    Ok(specs)
}

/// Whether a card for `req` may offer a lasting scope at all: not on a device source that is
/// granted once at a time only (`lasting: false`, share; preflight H17).
fn lasting_offered(req: &Request) -> bool {
    let family = req.target().family_root();
    match family.root() {
        Root::Device => crate::device::decl::sources()
            .get(family.as_str())
            .is_none_or(|src| src.lasting),
        _ => true,
    }
}

/// Whether a lasting allow of `req` may reach every conversation: not scheduled work, which
/// runs and spends unattended.
fn always_offered(req: &Request) -> bool {
    req.target().family_root().root() != Root::Schedules
}

/// The path an answered `Deny` of a request for `target` covers, by prefix: the family root,
/// or for scheduled work the target itself, so a deny of agent runs leaves reminders alone
/// while one of reminders, on the path above, covers the runs too.
fn deny_path(target: &ResourcePath) -> ResourcePath {
    match target.root() {
        Root::Schedules => target.clone(),
        _ => target.family_root(),
    }
}

/// The path and match a lasting `Allow` of `req` grants (not a site answer): see
/// [`Broker::answer`]. `asked`: a [`REQUEST_GRANT`] card, whose request is the grant asked for.
fn lasting_grant(req: &Request, asked: bool) -> Result<(ResourcePath, Match), String> {
    let target = req.target();
    if req.is_folder() {
        return Ok((target.clone(), Match::Files));
    }
    if asked {
        // What a folder holds is granted as asked: by prefix it would also cover changing
        // every file under the folder.
        let contents = req.verb() == path::Verb::Write && target.contents_of().is_some();
        let matching = if contents {
            Match::Exact
        } else {
            Match::Prefix
        };
        return Ok((target.clone(), matching));
    }
    Ok(match target.root() {
        Root::Fs | Root::Net => (target.clone(), Match::Exact),
        Root::Device => {
            let family = target.family_root();
            let src = crate::device::decl::sources()
                .get(family.as_str())
                .ok_or_else(|| format!("{family} is not a device source"))?;
            if !src.lasting {
                return Err(format!("{family} is allowed once at a time: allow it once"));
            }
            if family.as_str() == "/device/open" {
                // An `http(s)` link: its origin; any other scheme has none, so the exact link.
                match target.display_host() {
                    Some(_) => {
                        let s = target.as_str();
                        let end = s.match_indices('/').nth(4).map_or(s.len(), |(i, _)| i);
                        let origin = path::parse(&format!("{}/", &s[..end])).map_err(|e| e.0)?;
                        (origin, Match::Prefix)
                    }
                    None => (target.clone(), Match::Exact),
                }
            } else {
                (req.path().clone(), Match::Prefix)
            }
        }
        Root::Mcp | Root::Model | Root::Ui => (req.path().clone(), Match::Prefix),
        Root::Schedules | Root::Ext => (target.clone(), Match::Exact),
    })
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
    /// The conversation the call runs in (Durable's id, decimal); absent or Durable's hidden
    /// root conversation (`"1"`) for a call of no conversation (P10).
    conversation_id: Option<String>,
    /// The thread root of that conversation (`threadOf`); only with `conversation_id`.
    thread_id: Option<String>,
    tool: String,
    /// Kept as their text: an `mcp` request's card shows its `args` as written
    /// ([`Request::from_wire_text`]).
    requests: Vec<Box<serde_json::value::RawValue>>,
    agent_says: Option<String>,
    /// The call's canonical input, as the runtime reports it ([`super::input`]); an extension
    /// run reports none.
    input: Option<String>,
    /// An extension run's route token ([`crate::ui_runs`]): the run's pseudo-tool and
    /// conversation are then the route's, whatever `tool` and `conversation_id` say.
    route_token: Option<String>,
}

/// The conversation and thread a `broker_check` reports (P10): both checked to be Durable
/// conversation ids ([`valid_conversation_id`]); a `threadId` without a `conversationId` is
/// refused. A call reported in Durable's hidden root conversation, or in none, has no
/// conversation and no thread, and a thread reported as the root is none either: "This
/// conversation" is not offered there and no `conversation` grant matches it. The error is
/// the `invalid` verdict's detail.
fn call_ids(
    conversation: Option<String>,
    thread: Option<String>,
) -> Result<(Option<String>, Option<String>), String> {
    let Some(conversation) = conversation else {
        return match thread {
            Some(_) => Err("a threadId needs a conversationId".into()),
            None => Ok((None, None)),
        };
    };
    if !valid_conversation_id(&conversation) {
        return Err("conversationId is not a conversation id".into());
    }
    if thread.as_deref().is_some_and(|t| !valid_conversation_id(t)) {
        return Err("threadId is not a conversation id".into());
    }
    if conversation == ROOT_CONVERSATION_ID {
        return Ok((None, None));
    }
    Ok((
        Some(conversation),
        thread.filter(|t| visible_conversation_id(t)),
    ))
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

/// The extension tool `tool` belongs to: for a `run:<ext>/...` pseudo-tool, `<ext>`; otherwise
/// its owner in `tools` (advisory, as [`crate::ext::ExtTools`] says).
pub(crate) fn ext_of_tool(tool: &str, tools: &crate::ext::ExtTools) -> Option<String> {
    match tool.strip_prefix(crate::ui_runs::RUN_TOOL_PREFIX) {
        Some(rest) => rest.split('/').next().map(str::to_owned),
        None => tools.owner(tool),
    }
}

impl Broker {
    /// The lease token of task `task_id`, a call of `tool` attributed to `at`: its existing
    /// one (with the tool and attribution recorded first), or a new one (128 random bits, 32
    /// hex digits).
    fn lease_token(
        &self,
        task_id: &str,
        tool: &str,
        at: &Attribution,
    ) -> Result<String, PolicyError> {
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
            LiveCall {
                task: task_id.to_owned(),
                tool: tool.to_owned(),
                conversation: at.conversation.clone(),
                thread: at.thread.clone(),
                job: None,
            },
        );
        Ok(token)
    }

    /// The task a live lease token names; `None` for an unknown or ended token.
    pub fn lease_task(&self, token: &str) -> Option<String> {
        self.lease_call(token).map(|c| c.task)
    }

    /// The tool a live lease token's call runs, as the gate recorded it (the core's own record,
    /// never the caller's claim); `None` for an unknown or ended token.
    pub fn lease_tool(&self, token: &str) -> Option<String> {
        self.lease_call(token).map(|c| c.tool)
    }

    /// The extension a live lease token's call belongs to, from the tool the gate recorded for it
    /// (the core's record, never the caller's claim): for a `run:<ext>/...` pseudo-tool, `<ext>`;
    /// otherwise the owner of the tool in `tools` ([`crate::ext::ExtTools`], advisory). `None`
    /// for an unknown or ended token, or a tool no extension is known to own.
    pub fn lease_ext(&self, token: &str, tools: &crate::ext::ExtTools) -> Option<String> {
        ext_of_tool(&self.lease_tool(token)?, tools)
    }

    /// The thread root a live lease token's call is attributed to; `None` for an unknown or
    /// ended token, or a call of no conversation.
    pub fn lease_thread(&self, token: &str) -> Option<String> {
        self.lease_call(token).and_then(|c| c.thread)
    }

    /// The conversation and thread a live lease token's call is attributed to, as its audit
    /// rows name them; both `None` for no token, an unknown or ended one, or a call of no
    /// conversation.
    pub(crate) fn call_attribution(&self, call: Option<&str>) -> Attribution {
        call.and_then(|t| self.lease_call(t))
            .map(|c| c.attribution())
            .unwrap_or_default()
    }

    /// The tool call a live lease token names: its task, tool, conversation and thread.
    pub(crate) fn lease_call(&self, token: &str) -> Option<LiveCall> {
        let tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        tokens.by_token.get(token).cloned()
    }

    /// Ends task `task_id` (its tool call or extension run ended): its lease token, its leases
    /// (ruling O9) and its stored run record ([`crate::ui_runs`]) end, its pending approvals are
    /// cancelled, and everything it asked the user ends ([`asks::end_task`]), so it leaves the
    /// pending list (and its cap) and no answer to it is delivered. A host call of it still waiting on a
    /// card ends `CapabilityRequired` ([`Broker::ask`]). Returns how many approvals it
    /// cancelled.
    pub fn cancel_task(&self, task_id: &str) -> Result<usize, PolicyError> {
        {
            let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
            tokens.inputs.remove(task_id);
            if let Some(token) = tokens.by_task.remove(task_id) {
                tokens.by_token.remove(&token);
            }
        }
        self.end_waiters(|w| w.task == task_id);
        self.made.forget(task_id);
        self.stand_ins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(task_id);
        let now = self.clock.now_ms();
        let (ended, cancelled) = self.policy.with_tx(|tx| {
            let ended = crate::ui_runs::RunRoutes::end_in(tx, task_id)?;
            tx.execute(
                "UPDATE grants SET consumed = 1 WHERE scope = 'once' AND consumed = 0 \
                 AND approval IN (SELECT id FROM approvals WHERE task_id = ?1)",
                [task_id],
            )?;
            let cancelled = cancel_waiting(tx, Cancel::Task(task_id), now)?;
            asks::end_task(tx, task_id)?;
            // Its leases are over, so nothing is left to run under what it was asked about.
            tx.execute(
                "UPDATE approvals SET input_digest = NULL WHERE task_id = ?1",
                [task_id],
            )?;
            Ok((ended, cancelled))
        })?;
        if ended > 0 {
            // Its dialog, if it showed one, is gone with it.
            self.runs().inputs_changed();
        }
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
        // Read before the run is bound or the tool's extension looked up ([`Broker::gate_with`]).
        let resolved_at = self.forgets.load(Ordering::SeqCst);
        // An extension run's gate: Rust's route record names its pseudo-tool, conversation and
        // thread (spec §5.7). A run pseudo-tool any other way is refused, and so is any gate of
        // a run's task without its token, so no call picks its own attribution or reaches a
        // run's lease by naming its task.
        match args.route_token.as_deref() {
            Some(token) => {
                let bound = self
                    .runs
                    .bind(token, &args.task_id, self.clock.now_ms())
                    .map_err(|e| format!("CapabilityDenied: {e}"))?;
                let Some(run) = bound else {
                    return Ok(json!({
                        "verdict": "invalid",
                        "detail": "the run's route is unknown, used or expired",
                    }));
                };
                args.tool = run.tool;
                args.thread_id = Some(run.thread);
                args.conversation_id = Some(run.conversation);
            }
            None if args.tool.starts_with(crate::ui_runs::RUN_TOOL_PREFIX) => {
                return Ok(json!({
                    "verdict": "invalid",
                    "detail": "an extension run's gate names its route",
                }));
            }
            None => {
                let run = self
                    .runs
                    .run(&args.task_id)
                    .map_err(|e| format!("CapabilityDenied: {e}"))?;
                if run.is_some() {
                    return Ok(json!({
                        "verdict": "invalid",
                        "detail": "an extension run's gate names its route",
                    }));
                }
            }
        }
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
        let (conversation, thread) = match call_ids(args.conversation_id, args.thread_id) {
            Ok(ids) => ids,
            Err(detail) => return Ok(json!({ "verdict": "invalid", "detail": detail })),
        };
        // Only the extension that owns the tool may ask for its own paths, whatever the request says.
        let tools = self.ext_tools();
        let ext = crate::broker::ext_of_tool(&args.tool, &tools);
        let mut reqs = Vec::with_capacity(args.requests.len());
        for r in args.requests {
            let parsed = Request::from_wire_text(r.get(), ext.as_deref());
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
        // A schedule at a time the clocks skip is refused before any card: the user would approve a time that never comes.
        if let Some(detail) = reqs.iter().find_map(|r| self.skipped_schedule_time(r)) {
            return Ok(json!({ "verdict": "invalid", "detail": detail }));
        }
        // `request_grant` asks for lasting access, which a source allowed one use at a time
        // (share) never takes: refused here rather than filing a card no answer could allow
        // (final review M5).
        if args.tool == REQUEST_GRANT {
            if let Some(req) = reqs
                .iter()
                .find(|r| r.path().root() == Root::Ext || !lasting_offered(r) || !always_offered(r))
            {
                let why = if req.path().root() == Root::Ext {
                    "is its extension's own"
                } else if always_offered(req) {
                    "is allowed one use at a time, on its card"
                } else {
                    "is asked for on its own card, in its conversation"
                };
                return Ok(json!({
                    "verdict": "invalid",
                    "detail": format!(
                        "{} {why}: request_grant cannot ask for it",
                        req.target().family_root()
                    ),
                }));
            }
        }
        let pickers = self
            .gate_pickers(&args.task_id, thread.as_deref(), &reqs)
            .map_err(|e| format!("CapabilityDenied: {e}"))?;
        let pickers = match pickers {
            Ok(p) => p,
            // The call ends here (design "When it appears" step 3), with the typed error as
            // the refusal's text: no card.
            Err(e) => return Ok(json!({ "verdict": "invalid", "detail": e.to_host_error() })),
        };
        #[cfg(test)]
        if let Some(hook) = self.before_gate.lock().unwrap().take() {
            hook(self);
        }
        let verdict = self
            .gate_with(
                &args.task_id,
                conversation.as_deref(),
                thread.as_deref(),
                &args.tool,
                &reqs,
                args.agent_says,
                &pickers,
                args.input.as_deref().map(input::digest),
                Some(resolved_at),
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
            GateVerdict::Changed => {
                json!({ "verdict": "deny", "capability": "", "reason": "changed" })
            }
        })
    }

    /// The refusal text for a `schedules` request whose raw local `at` falls in a gap of its `zone` (the broker clock's
    /// zone without one); `None` for any other request. `schedule_create` makes the same check when it runs, in case
    /// the zone data changes between the card and the run.
    fn skipped_schedule_time(&self, req: &Request) -> Option<String> {
        if req.path().root() != Root::Schedules {
            return None;
        }
        let at = req.args().get("at")?.as_str()?;
        let tz = match req.args().get("zone").and_then(Value::as_str) {
            Some(zone) => jiff::tz::db().get(zone).ok()?,
            None => self.clock.zone(),
        };
        crate::zone::gap_refusal(&tz, at)
    }

    /// The card pickers of a gate's requests (P9; design "When it appears"): for each request on
    /// a source with choices that would file a new card, its picker
    /// ([`Broker::picker_or_covered`], the choices call to Kotlin), made before the gate's
    /// transaction, or [`GatePick::Covered`] for an `askArg` request with nothing left to pick;
    /// [`GatePick::None`] for every other request. The inner `Err` is the typed error that
    /// ends the call with no card: Android's permission off, an empty or broken list, or (after
    /// this call's pick left out every item a request names) `none_allowed`. Blocks: `broker_check` runs on the blocking pool.
    fn gate_pickers(
        &self,
        task_id: &str,
        thread: Option<&str>,
        reqs: &[Request],
    ) -> Result<Result<Vec<GatePick>, crate::device::DeviceError>, PolicyError> {
        let mut out = Vec::with_capacity(reqs.len());
        for req in reqs {
            if items_request(req).is_none() {
                out.push(GatePick::None);
                continue;
            }
            let plan = self
                .policy
                .with_tx(|tx| self.plan_request(tx, task_id, req, None, thread))?;
            match plan {
                Planned::New { .. } => {
                    match self.picker_or_covered(req, Leases::OfCall(task_id), thread) {
                        Ok(Some(p)) => out.push(GatePick::Card(p)),
                        Ok(None) => out.push(GatePick::Covered),
                        Err(e) => return Ok(Err(e)),
                    }
                }
                Planned::NoneAllowed(items) => {
                    return Ok(Err(crate::device::DeviceError::NoneAllowed { items }))
                }
                _ => out.push(GatePick::None),
            }
        }
        Ok(Ok(out))
    }

    /// Test-only: one `broker_check` host call with arguments `json`, as the runtime's gate
    /// sends it.
    #[cfg(feature = "test-hooks")]
    pub fn broker_check_for_test(&self, json: &str) -> Result<Value, String> {
        self.check_json(json)
    }

    /// The approval host functions: `broker_check` (the `beforeTool` gate),
    /// `broker_task_ended` (a gated tool call ended; see [`Broker::cancel_task`]) and
    /// `broker_abort` (a host call's caller aborted; see [`Broker::abort_host_call`]).
    pub(crate) fn host_fns(self: &Arc<Self>) -> HostTable {
        let mut t = HostTable::new();
        let b = self.clone();
        let check: HostFn = json_host_fn(move |json: String| {
            let b = b.clone();
            // On the blocking pool: a picker's choices call reaches Kotlin (P9).
            async move {
                tokio::task::spawn_blocking(move || b.check_json(&json).map(|v| v.to_string()))
                    .await
                    .map_err(|e| format!("CapabilityDenied: the gate task failed: {e}"))?
            }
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

    /// A grant asked for on what a folder holds is exact: by prefix it would also let every
    /// file under the folder be changed, which the card does not say.
    #[test]
    fn asked_write_of_folder_contents_is_exact() {
        let req = Request::fs_contents(path::Verb::Write, "/files/photos").unwrap();
        let (path, matching) = lasting_grant(&req, true).unwrap();
        assert_eq!(path.as_str(), "/fs/files/photos/");
        assert_eq!(matching, Match::Exact);
    }
    use crate::broker::capability::Defaults;
    use crate::broker::{card, wire, AskPass, CardExtras, SystemClock};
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
        json!({"verb": "write", "path": "/fs/files/notes.md"})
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

    /// The package look-up's card is a read of the registry's origin path, so an Allow of it covers no package's
    /// document or file: only the look-up takes it as permission, and fetches under its own job.
    #[test]
    fn an_allowed_package_look_up_covers_no_package() {
        let registry = crate::jsbuild::packages::REGISTRY;
        let get = |url: String| Request::net("GET", &url).unwrap();
        for scope in [
            GrantScope::Once,
            GrantScope::Conversation,
            GrantScope::Always,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let b = broker(dir.path());
            assert!(look_up_asks(&b, "t1", "7"));
            let card = b.pending().unwrap().remove(0);
            assert_eq!(
                card.what,
                "propose_extension wants to look up packages on npm (registry.npmjs.org)"
            );
            assert!(
                !card.site_allowed && card.domain.is_none(),
                "{:?}",
                card.what
            );
            for wider in [
                ApprovalAnswer::AllowSite(scope),
                ApprovalAnswer::AllowSubdomains(scope),
            ] {
                assert!(b.answer(&card.id, wider).is_err(), "{scope:?}");
            }
            b.answer(&card.id, ApprovalAnswer::Allow(scope)).unwrap();
            // The next gate of the call opens its leases.
            let lease = gated(&b, "t1", "propose_extension", "7");
            for url in [
                format!("{registry}/"),
                format!("{registry}/?text=my+notes"),
                format!("{registry}/yaml"),
                format!("{registry}/yaml/-/yaml-2.0.0.tgz"),
                format!("{registry}/@s/n"),
            ] {
                assert!(
                    b.authorize(&get(url.clone()), None, Some(&lease)).is_err(),
                    "{scope:?}: {url}"
                );
            }
            if scope != GrantScope::Once {
                // Nor under another call, or none: the lasting grant is for the look-up alone.
                let page = get(format!("{registry}/"));
                assert!(b.authorize(&page, None, None).is_err(), "{scope:?}");
                let other = json!({"taskId": "t3", "tool": "web_fetch", "conversationId": "7",
                    "threadId": "7",
                    "requests": [{"verb": "read", "path": "/net/https/org.npmjs.registry/",
                                  "args": {"method": "GET", "url": format!("{registry}/")}}]});
                let v = b.check_json(&other.to_string()).unwrap();
                assert_eq!(v["verdict"], "ask", "{scope:?}: {v}");
                assert!(!look_up_asks(&b, "t2", "7"), "{scope:?}");
                let grants = b.admin().list().unwrap();
                let lasting: Vec<_> = grants.iter().filter(|g| !g.is_lease()).collect();
                assert_eq!(lasting.len(), 1, "{grants:?}");
                assert_eq!(card::grant_sentence(lasting[0]), "Look up packages on npm");
            }
        }
    }

    fn look_up() -> Request {
        Request::package_look_up()
    }

    /// No declaration of a tool's or an extension's can name the look-up's holder.
    #[test]
    fn a_declaration_cannot_name_the_look_ups_holder() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let call = json!({"taskId": "t1", "tool": "web_fetch",
            "requests": [{"verb": "read", "path": "/net/https/org.npmjs.registry/",
                          "args": {"heldBy": "package-store"}}]});
        let v = b.check_json(&call.to_string()).unwrap();
        assert_eq!(v["verdict"], "invalid", "{v}");
        assert!(b.pending().unwrap().is_empty());
        // Its stored form is read back, for the card's answer.
        let stored = Request::package_look_up().to_json();
        assert_eq!(
            Request::from_json(&stored).unwrap(),
            Request::package_look_up()
        );
    }

    /// The lease of a gated call of `tool` in `conversation`.
    fn gated(b: &Broker, task: &str, tool: &str, conversation: &str) -> String {
        let call = json!({"taskId": task, "tool": tool, "requests": [],
            "conversationId": conversation, "threadId": conversation});
        b.check_json(&call.to_string()).unwrap()["lease"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Whether the look-up of a new call in `conversation` waits on a card, which is then left unanswered.
    fn look_up_asks(b: &Broker, task: &str, conversation: &str) -> bool {
        let lease = gated(b, task, "propose_extension", conversation);
        let extras = CardExtras::default();
        match b.ask_pass(&look_up(), None, Some(&lease), None, true, &extras) {
            Ok(_) => false,
            Err(AskPass::Wait(_)) => true,
            Err(AskPass::Refused(e)) => panic!("refused: {e:?}"),
        }
    }

    /// Files the look-up's card for a new call and answers it `Allow` in `scope`.
    fn allow_a_look_up(b: &Arc<Broker>, scope: GrantScope) {
        assert!(look_up_asks(b, "allowed", "7"));
        let card = b.pending().unwrap().pop().unwrap();
        b.answer(&card.id, ApprovalAnswer::Allow(scope)).unwrap();
    }

    /// A tool can declare a read of the registry's origin in its permissions; what the user allows on its card is
    /// not the look-up's permission.
    #[test]
    fn a_tools_allow_of_the_front_page_is_not_the_look_up() {
        for scope in [GrantScope::Conversation, GrantScope::Always] {
            let dir = tempfile::tempdir().unwrap();
            let b = broker(dir.path());
            let call = json!({"taskId": "t1", "tool": "web_fetch", "conversationId": "7", "threadId": "7",
                "requests": [{"verb": "read", "path": "/net/https/org.npmjs.registry/"}]});
            let v = b.check_json(&call.to_string()).unwrap();
            assert_eq!(v["verdict"], "ask", "{v}");
            let card = b.pending().unwrap().remove(0);
            b.answer(&card.id, ApprovalAnswer::Allow(scope)).unwrap();
            let grants = b.admin().list().unwrap();
            let lasting: Vec<_> = grants.iter().filter(|g| !g.is_lease()).collect();
            assert_ne!(card::grant_sentence(lasting[0]), "Look up packages on npm");
            assert!(look_up_asks(&b, "t2", "7"), "{scope:?}");
        }
    }

    #[test]
    fn a_conversations_look_up_allow_covers_that_conversation_alone() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        allow_a_look_up(&b, GrantScope::Conversation);
        assert!(!look_up_asks(&b, "t1", "7"));
        assert!(look_up_asks(&b, "t2", "8"));
    }

    #[test]
    fn removing_the_look_up_grant_in_settings_makes_the_next_one_ask() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        allow_a_look_up(&b, GrantScope::Always);
        assert!(!look_up_asks(&b, "t1", "7"));
        let grants = b.admin().list().unwrap();
        let grant = grants.iter().find(|g| !g.is_lease()).unwrap();
        assert_eq!(card::grant_sentence(grant), "Look up packages on npm");
        b.admin().revoke(grant.id).unwrap();
        assert!(look_up_asks(&b, "t2", "7"));
    }

    /// Only the grant the look-up's own card mints is named for it.
    #[test]
    fn a_grant_of_a_page_or_a_site_is_not_named_a_package_look_up() {
        let sentence = |path: &str, matching: Match| {
            card::grant_sentence(&super::super::Grant {
                id: 1,
                verb: Verb::Read,
                path: crate::broker::path::parse(path).unwrap(),
                matching,
                mode: Mode::Allow,
                scope: GrantScope::Always,
                conversation: None,
                created_ms: 0,
                expires_ms: None,
                consumed: false,
                label: None,
                args_pin: None,
                approval: None,
            })
        };
        assert_eq!(
            sentence("/net/https/org.npmjs.registry/", Match::Prefix),
            "Open pages on registry.npmjs.org"
        );
        assert_eq!(
            sentence("/net/https/org.npmjs.registry/yaml", Match::Exact),
            "Open the page https://registry.npmjs.org/yaml"
        );
        // The root page, allowed on a page's card, is a page.
        assert_eq!(
            sentence("/net/https/org.npmjs.registry/", Match::Exact),
            "Open the page https://registry.npmjs.org/"
        );
        assert_eq!(
            sentence("/net/https/org.example/", Match::Exact),
            "Open the page https://example.org/"
        );
    }

    #[test]
    fn a_cards_note_is_stored_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let call = json!({"taskId": "t1", "tool": "propose_extension", "requests": []});
        let lease = b.check_json(&call.to_string()).unwrap()["lease"]
            .as_str()
            .unwrap()
            .to_owned();
        let req = Request::net_origin(Verb::Read, "https://registry.npmjs.org").unwrap();
        let note = vec!["First line.".to_owned(), "Second line.".to_owned()];
        let extras = CardExtras {
            note: note.clone(),
            ..CardExtras::default()
        };
        let asked = b.ask_pass(&req, None, Some(&lease), None, true, &extras);
        assert!(matches!(asked, Err(AskPass::Wait(_))));
        assert_eq!(b.pending().unwrap()[0].note, note);
        // A card filed with none has none.
        check(&b, "t2", "write", files_write());
        assert!(b.pending().unwrap()[1].note.is_empty());
    }

    /// Scheduling is never allowed everywhere: `request_grant` for it is refused at the gate,
    /// with no card.
    #[test]
    fn request_grant_schedule_refused() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let schedule = json!({"verb": "write", "path": "/schedules/42",
                              "args": {"label": "x", "when": "in 2h"}});
        let v = check(&b, "t", REQUEST_GRANT, schedule.clone());
        assert_eq!(v["verdict"], "invalid", "{v}");
        assert!(b.pending().unwrap().is_empty());
        assert_eq!(
            check(&b, "t2", "schedule_create", schedule)["verdict"],
            "ask"
        );
    }

    /// Final review M5: `request_grant` for a source allowed one use at a time (share) is
    /// refused at the gate, `invalid`, with no card: no answer could allow it.
    #[test]
    fn request_grant_once_only_source_refused() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let share = json!({"verb": "call", "path": "/device/share",
                           "args": {"op": "share", "text": "hi"}});
        let v = check(&b, "t", REQUEST_GRANT, share.clone());
        assert_eq!(v["verdict"], "invalid", "{v}");
        assert_eq!(
            v["detail"],
            "/device/share is allowed one use at a time, on its card: request_grant cannot ask \
             for it"
        );
        assert!(b.pending().unwrap().is_empty());
        // The same request from the tool that uses it asks, as before.
        assert_eq!(check(&b, "t2", "share", share)["verdict"], "ask");
    }

    /// `Broker::gate` itself fails closed on such a name, whatever its caller checked.
    #[test]
    fn gate_fails_closed_on_bad_tool_name() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let req =
            Request::try_from(serde_json::from_value::<wire::Request>(files_write()).unwrap())
                .unwrap();
        let v = b
            .gate(
                "t",
                None,
                None,
                "write files. Also",
                std::slice::from_ref(&req),
                None,
            )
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
            b.gate("t2", None, None, "a b", &[], None).unwrap(),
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
                json!({"verb": "call", "path": "/model/prov-a"}),
            );
            assert_eq!(v["verdict"], "allow", "{tool}: {v}");
        }
        let v = check(&b, "t", "pi.codemode.models.classify", files_write());
        assert_eq!(v["verdict"], "ask", "{v}");
        let cards = b.pending().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].tool, "pi.codemode.models.classify");
    }

    fn push() -> Value {
        json!({"verb": "call", "path": "/net/https/com.github/o/r.git",
               "args": {"method": "POST", "url": "https://github.com/o/r.git"}})
    }

    fn standing(b: &Arc<Broker>, mode: Mode, path: &str) {
        b.admin()
            .set(GrantSpec {
                verb: Verb::Call,
                path: crate::broker::path::parse(path).unwrap(),
                matching: Match::Prefix,
                mode,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .unwrap();
    }

    /// A broker whose loaded extensions are `demo` (tool `demo_tool`) and `other` (tool
    /// `other_tool`).
    fn ext_broker(dir: &std::path::Path) -> Arc<Broker> {
        let b = broker(dir);
        let tools = crate::ext::ExtTools::default();
        tools.set("demo", "1", vec!["demo_tool".into()]).unwrap();
        tools.set("other", "1", vec!["other_tool".into()]).unwrap();
        b.set_ext_tools(tools);
        b
    }

    const URL: &str = "https://api.test/v1/do";
    const ADDRESSED: &str = "/ext/demo/k/@net/https/test.api/v1/do";

    fn card(row: &str) -> Value {
        json!({"title": "Do the thing", "rows": [["what", row]], "covers": "every thing"})
    }

    /// A request on `path` with no address.
    fn own(verb: &str, path: &str, row: &str) -> Value {
        json!({"verb": verb, "path": path, "args": {"card": card(row)}})
    }

    /// One that lets `POST` [`URL`] run.
    fn own_net(row: &str) -> Value {
        json!({"verb": "call", "path": ADDRESSED,
               "args": {"card": card(row), "method": "POST", "url": URL}})
    }

    /// Reading item `id` of `demo`, whose card can also answer for all of them.
    fn item(id: &str) -> Value {
        let mut r = own("read", &format!("/ext/demo/items/{id}"), id);
        r["args"]["card"]["listed"] = json!(format!("Read item {id}"));
        r["args"]["card"]["wider"] = json!({"path": "/ext/demo/items", "name": "all items",
            "covers": "Every item.", "listed": "Read all items"});
        r
    }

    fn plain_post() -> Value {
        json!({"verb": "call", "path": "/net/https/test.api/v1/do",
               "args": {"method": "POST", "url": URL}})
    }

    fn answer(b: &Broker, task: &str, tool: &str, request: Value, answer: ApprovalAnswer) {
        let v = check(b, task, tool, request);
        assert_eq!(v["verdict"], "ask", "{v}");
        let id = ApprovalId(v["approvalId"].as_str().unwrap().to_owned());
        b.answer(&id, answer).unwrap();
    }

    fn allow(b: &Broker, task: &str, tool: &str, request: Value, scope: GrantScope) {
        answer(b, task, tool, request, ApprovalAnswer::Allow(scope));
    }

    /// The verdict on `request` for a new call of `demo_tool` in conversation `thread`.
    fn verdict_in(b: &Broker, task: &str, thread: &str, request: Value) -> Value {
        let args = json!({"taskId": task, "tool": "demo_tool", "requests": [request],
                          "conversationId": thread, "threadId": thread});
        b.check_json(&args.to_string()).unwrap()
    }

    /// Every grant as `<verb> <path> <match> <mode> <label>`.
    fn grants(b: &Arc<Broker>) -> Vec<String> {
        let label = |g: &super::super::Grant| g.label.clone().unwrap_or_else(|| "-".into());
        b.admin()
            .list()
            .unwrap()
            .iter()
            .map(|g| {
                format!(
                    "{} {} {} {} {}",
                    g.verb,
                    g.path,
                    g.matching.as_str(),
                    super::super::mode_str(g.mode),
                    label(g)
                )
            })
            .collect()
    }

    #[test]
    fn no_card_is_filed_for_an_extension_forgotten_while_its_gate_was_in_flight() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        *b.before_gate.lock().unwrap() = Some(Broker::forgetting_extension);
        let v = check(&b, "t1", "demo_tool", own("call", "/ext/demo/k", "a"));
        assert_eq!(v["verdict"], "deny", "{v}");
        assert!(b.pending().unwrap().is_empty());
        // A gate that starts afterwards asks as usual.
        let v = check(&b, "t2", "demo_tool", own("call", "/ext/demo/k", "a"));
        assert_eq!(v["verdict"], "ask", "{v}");
    }

    /// Only the extension that owns the tool asks for its paths: no other tool files a card for
    /// one, nor does one that nobody owns, nor `request_grant`.
    #[test]
    fn an_own_path_is_asked_for_by_its_extensions_tools_only() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        for request in [own("read", "/ext/demo/k", "a"), own_net("a"), item("1")] {
            for tool in ["other_tool", "nobodys_tool", REQUEST_GRANT] {
                let v = check(&b, "t", tool, request.clone());
                assert_eq!(v["verdict"], "invalid", "{tool}: {v}");
            }
        }
        assert!(b.pending().unwrap().is_empty());
        for (n, request) in [own("read", "/ext/demo/k", "a"), own_net("a"), item("1")]
            .into_iter()
            .enumerate()
        {
            let v = check(&b, &format!("t{n}"), "demo_tool", request);
            assert_eq!(v["verdict"], "ask", "{v}");
        }
    }

    /// `request_grant` asks for no extension's own path, its own extension's included.
    #[test]
    fn request_grant_never_asks_for_an_own_path() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let v = check(
            &b,
            "t",
            REQUEST_GRANT,
            own("read", "/ext/request-grant/k", "a"),
        );
        assert_eq!(v["verdict"], "invalid", "{v}");
        assert!(b.pending().unwrap().is_empty());
    }

    /// A row holds a web address in full, however long percent-encoding makes it: a fetch of
    /// five 2,000-character addresses is asked about, each whole.
    #[test]
    fn an_own_request_shows_long_addresses_whole() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let page = format!("https://a.example/{}", "%C3%A9".repeat(2000));
        let mut r = own_net("a");
        r["args"]["card"]["rows"] = json!(vec![json!(["page", page]); 5]);
        assert_eq!(check(&b, "t", "demo_tool", r)["verdict"], "ask");
    }

    #[test]
    fn an_own_request_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let refused = |request: Value| {
            let v = check(&b, "t", "demo_tool", request.clone());
            assert_eq!(v["verdict"], "invalid", "{request}: {v}");
        };
        let rows = |n: usize, label: usize, value: usize| -> Value {
            (0..n)
                .map(|_| json!(["l".repeat(label), "v".repeat(value)]))
                .collect()
        };
        for (field, value) in [
            ("ext", json!("demo")),
            ("key", json!("k")),
            ("title", json!("")),
            ("title", json!("   ")),
            ("title", json!("t".repeat(81))),
            ("title", json!("a\nb")),
            ("title", json!("a\u{202e}b")),
            ("covers", json!("")),
            ("covers", json!("c".repeat(201))),
            ("covers", json!("a\u{2028}b")),
            ("covers", json!(null)),
            ("listed", json!("")),
            ("listed", json!("l".repeat(201))),
            ("listed", json!("a\u{200b}b")),
            ("listed", json!(null)),
            ("rows", json!("x")),
            ("rows", json!([["only-a-label"]])),
            ("rows", json!([["a", "b", "c"]])),
            ("rows", json!([["a", 1]])),
            ("rows", json!([["", "v"]])),
            ("rows", json!([["l", ""]])),
            ("rows", json!([["l", "a\tb"]])),
            ("rows", json!([["l\u{200b}", "v"]])),
            ("rows", rows(21, 1, 1)),
            ("rows", rows(1, 41, 1)),
            ("rows", rows(1, 1, 25_001)),
            // Over the total cap, each row within its own.
            ("rows", rows(6, 40, 25_000)),
        ] {
            for mut r in [own_net("a"), own("call", "/ext/demo/k", "a"), item("1")] {
                r["args"]["card"][field] = value.clone();
                refused(r);
            }
        }
        for missing in ["title", "rows"] {
            let mut r = own("call", "/ext/demo/k", "a");
            r["args"]["card"].as_object_mut().unwrap().remove(missing);
            refused(r);
        }
        // A card, and an address's method and URL where the path has one, and nothing else.
        for missing in ["card", "method", "url"] {
            let mut r = own_net("a");
            r["args"].as_object_mut().unwrap().remove(missing);
            refused(r);
        }
        refused(json!({"verb": "call", "path": "/ext/demo/k"}));
        for (extra, value) in [
            ("always_ask", json!(true)),
            ("named", json!({})),
            ("method", json!("POST")),
            ("url", json!(URL)),
        ] {
            let mut r = own("call", "/ext/demo/k", "a");
            r["args"][extra] = value;
            refused(r);
        }
        let mut r = own_net("a");
        r["args"]["always_ask"] = json!(true);
        refused(r);
        // The address, the method and the path agree, and the request can change things.
        for (field, value) in [
            ("url", "https://api.test/v1/other"),
            ("url", "http://api.test/v1/do"),
            ("url", "https://api.test:8443/v1/do"),
            ("method", "GET"),
            ("method", "head"),
            ("method", "PO ST"),
        ] {
            let mut r = own_net("a");
            r["args"][field] = json!(value);
            refused(r);
        }
        for verb in ["read", "write"] {
            let mut r = own_net("a");
            r["verb"] = json!(verb);
            refused(r);
        }
        // Only the canonical text of a path.
        for path in [
            "/ext",
            "/ext/demo",
            "/ext/demo/",
            "/ext/demo/k/",
            "/ext/demo/%6B",
            "/ext/demo/a%2fb",
            "/ext/demo/x/../k",
            "/ext/demo/x/%2e%2e",
        ] {
            refused(own("read", path, "a"));
        }
        // A `net` request takes no card.
        for gone in ["named", "card", "pages", "opens_pages", "covers", "push"] {
            let mut r = plain_post();
            r["args"][gone] = card("a");
            refused(r);
        }
        assert!(b.pending().unwrap().is_empty());
        // At the limits it asks.
        let mut full = own("write", "/ext/demo/k", "a");
        full["args"]["card"]["title"] = json!("t".repeat(80));
        full["args"]["card"]["covers"] = json!("c".repeat(200));
        full["args"]["card"]["listed"] = json!("l".repeat(200));
        full["args"]["card"]["rows"] = rows(20, 1, 1);
        assert_eq!(check(&b, "t", "demo_tool", full)["verdict"], "ask");
    }

    /// The wider scope is a parent of the request's own path, below the extension, with all its
    /// words, and never on a request with an address.
    #[test]
    fn a_wider_scope_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let refused = |request: Value| {
            let v = check(&b, "t", "demo_tool", request.clone());
            assert_eq!(v["verdict"], "invalid", "{request}: {v}");
        };
        for (field, value) in [
            ("path", json!("/ext/demo/items/1")),
            ("path", json!("/ext/demo/items/1/below")),
            ("path", json!("/ext/demo/item")),
            ("path", json!("/ext/demo/search")),
            ("path", json!("/ext/demo")),
            ("path", json!("/ext/demo/")),
            ("path", json!("/ext/other/items")),
            ("path", json!("/net/https/test.api/")),
            ("path", json!(["items"])),
            ("name", json!("")),
            ("name", json!("n".repeat(41))),
            ("name", json!("a\nb")),
            // The name completes "Allow …", so it cannot read as one of PiDroid's buttons.
            ("name", json!("this one")),
            ("name", json!("once")),
            ("name", json!("All items")),
            ("name", json!("allitems")),
            ("name", json!("all")),
            ("name", json!("all ")),
            ("name", json!("all  \u{3164}")),
            ("covers", json!("c".repeat(201))),
            ("listed", json!("l".repeat(201))),
            ("extra", json!("x")),
        ] {
            let mut r = item("1");
            r["args"]["card"]["wider"][field] = value;
            refused(r);
        }
        for missing in ["path", "name", "covers", "listed"] {
            let mut r = item("1");
            r["args"]["card"]["wider"]
                .as_object_mut()
                .unwrap()
                .remove(missing);
            refused(r);
        }
        let mut addressed = own_net("a");
        addressed["path"] = json!("/ext/demo/items/k/@net/https/test.api/v1/do");
        assert_eq!(
            check(&b, "a", "demo_tool", addressed.clone())["verdict"],
            "ask"
        );
        for path in ["/ext/demo/items", "/ext/demo/items/k"] {
            addressed["args"]["card"]["wider"] = item("1")["args"]["card"]["wider"].clone();
            addressed["args"]["card"]["wider"]["path"] = json!(path);
            refused(addressed.clone());
        }
        // Any parent, not only the nearest.
        let mut deep = own("read", "/ext/demo/a/b/c", "x");
        deep["args"]["card"]["wider"] =
            json!({"path": "/ext/demo/a", "name": "all n", "covers": "c", "listed": "l"});
        assert_eq!(check(&b, "d", "demo_tool", deep)["verdict"], "ask");
    }

    /// A lasting allow is of the verb and the path, whatever the rows; one with an address lets
    /// the call that asked make the plain request, and no other call.
    #[test]
    fn a_lasting_allow_covers_its_verb_and_path_only() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let bare = |verb, row| own(verb, "/ext/demo/k", row);
        allow(&b, "t1", "demo_tool", own_net("a"), GrantScope::Always);
        allow(&b, "t2", "demo_tool", bare("read", "a"), GrantScope::Always);
        assert_eq!(
            grants(&b),
            [
                format!("call {ADDRESSED} exact allow Do the thing"),
                "read /ext/demo/k exact allow Do the thing".into(),
            ]
        );
        let v = check(&b, "t3", "demo_tool", own_net("another row"));
        assert_eq!(v["verdict"], "allow", "{v}");
        let lease = v["lease"].as_str().unwrap().to_owned();
        b.authorize(&parsed(plain_post()), None, Some(&lease))
            .unwrap();
        assert_eq!(b.check(&parsed(plain_post()), Some(&lease)), Mode::Allow);
        // That method and that URL, query included.
        for (method, url) in [
            ("PUT", URL),
            ("GET", URL),
            ("POST", "https://api.test/v1/do?q=1"),
            ("POST", "https://api.test/v1/do/x"),
            ("POST", "https://api.test/"),
        ] {
            let other = Request::net(method, url).unwrap();
            assert!(
                b.authorize(&other, None, Some(&lease)).is_err(),
                "{method} {url}"
            );
        }
        // Not once the call has ended.
        b.cancel_task("t3").unwrap();
        assert!(b
            .authorize(&parsed(plain_post()), None, Some(&lease))
            .is_err());
        assert_eq!(
            check(&b, "t4", "demo_tool", bare("read", "z"))["verdict"],
            "allow"
        );
        // Another call that did not ask, though the grant is there.
        let v = check(&b, "t5", "demo_tool", bare("read", "z"));
        let lease = v["lease"].as_str().unwrap().to_owned();
        assert!(b
            .authorize(&parsed(plain_post()), None, Some(&lease))
            .is_err());
        assert!(b.authorize(&parsed(plain_post()), None, None).is_err());
        for (n, other) in [
            bare("write", "a"),
            bare("call", "a"),
            own("read", "/ext/demo/k2", "a"),
            own("read", "/ext/demo/k/below", "a"),
            plain_post(),
        ]
        .into_iter()
        .enumerate()
        {
            let v = check(&b, &format!("o{n}"), "demo_tool", other.clone());
            assert_eq!(v["verdict"], "ask", "{other}");
        }
    }

    /// A Once answer is for the exact rows its card showed, and lets the plain request run
    /// under its own lease.
    #[test]
    fn a_once_answer_on_an_own_path_is_pinned_to_its_card() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        allow(&b, "t1", "demo_tool", own_net("a"), GrantScope::Once);
        let v = check(&b, "t1", "demo_tool", own_net("a"));
        assert_eq!(v["verdict"], "allow", "{v}");
        let lease = v["lease"].as_str().unwrap().to_owned();
        b.authorize(&parsed(plain_post()), None, Some(&lease))
            .unwrap();
        assert_eq!(check(&b, "t1", "demo_tool", own_net("b"))["verdict"], "ask");
        assert_eq!(check(&b, "t2", "demo_tool", own_net("a"))["verdict"], "ask");
        let mut listed = own_net("a");
        listed["args"]["card"]["listed"] = json!("Another line");
        assert_eq!(check(&b, "t1", "demo_tool", listed)["verdict"], "ask");
    }

    /// Both scopes a card offers, allowed and denied: each reaches its own path and no other,
    /// a wider deny beats a narrower allow, and a conversation's answer stays in it.
    #[test]
    fn the_wider_answer_covers_every_item_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let search = || own("read", "/ext/demo/search", "x");
        allow(&b, "t1", "demo_tool", item("1"), GrantScope::Always);
        assert_eq!(check(&b, "t2", "demo_tool", item("1"))["verdict"], "allow");
        assert_eq!(check(&b, "t3", "demo_tool", item("2"))["verdict"], "ask");
        answer(
            &b,
            "t4",
            "demo_tool",
            item("3"),
            ApprovalAnswer::AllowWider(GrantScope::Always),
        );
        assert_eq!(
            grants(&b),
            [
                "read /ext/demo/items/1 exact allow Read item 1",
                "read /ext/demo/items prefix allow Read all items",
            ]
        );
        assert_eq!(check(&b, "t5", "demo_tool", item("2"))["verdict"], "allow");
        assert_eq!(check(&b, "t6", "demo_tool", search())["verdict"], "ask");
        let write = own("write", "/ext/demo/items/1", "x");
        assert_eq!(check(&b, "t7", "demo_tool", write)["verdict"], "ask");
        // Neither lets a request to an address below it run, or asks for it silently.
        let mut below = own_net("a");
        below["path"] = json!("/ext/demo/items/k/@net/https/test.api/v1/do");
        assert_eq!(check(&b, "t8", "demo_tool", below)["verdict"], "ask");

        // In another store: a deny of all beats an allow of one.
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        allow(&b, "t1", "demo_tool", item("1"), GrantScope::Always);
        answer(
            &b,
            "t2",
            "demo_tool",
            item("2"),
            ApprovalAnswer::DenyWider(GrantScope::Always),
        );
        for id in ["1", "2", "3"] {
            let v = check(&b, &format!("d{id}"), "demo_tool", item(id));
            assert_eq!(v["verdict"], "deny", "{id}: {v}");
        }
        assert_eq!(check(&b, "t3", "demo_tool", search())["verdict"], "ask");
    }

    #[test]
    fn a_wider_answer_in_a_conversation_stays_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let v = verdict_in(&b, "t1", "7", item("1"));
        let id = ApprovalId(v["approvalId"].as_str().unwrap().to_owned());
        b.answer(&id, ApprovalAnswer::AllowWider(GrantScope::Conversation))
            .unwrap();
        assert_eq!(verdict_in(&b, "t2", "7", item("2"))["verdict"], "allow");
        assert_eq!(verdict_in(&b, "t3", "8", item("2"))["verdict"], "ask");
    }

    /// The wider answers are refused for one use, and on a card that offers none; the card
    /// still waits then.
    #[test]
    fn a_wider_answer_needs_a_lasting_scope_and_a_card_that_offers_it() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        for (task, request, scope) in [
            ("t1", item("1"), GrantScope::Once),
            ("t2", own("read", "/ext/demo/k", "a"), GrantScope::Always),
            ("t3", own_net("a"), GrantScope::Always),
            ("t4", plain_post(), GrantScope::Always),
        ] {
            let v = check(&b, task, "demo_tool", request);
            let id = ApprovalId(v["approvalId"].as_str().unwrap().to_owned());
            for wrong in [
                ApprovalAnswer::AllowWider(scope),
                ApprovalAnswer::DenyWider(scope),
            ] {
                let e = b.answer(&id, wrong).unwrap_err();
                assert!(matches!(e, BrokerError::InvalidGrant(_)), "{task}: {e}");
            }
        }
        assert_eq!(b.pending().unwrap().len(), 4);
        assert!(b.admin().list().unwrap().is_empty());
    }

    #[test]
    fn a_lasting_deny_on_an_own_path_is_of_that_path_alone() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        for (task, request) in [
            ("t1", own_net("a")),
            ("t2", own("read", "/ext/demo/k", "a")),
        ] {
            let deny = ApprovalAnswer::Deny(GrantScope::Always);
            answer(&b, task, "demo_tool", request, deny);
        }
        assert_eq!(
            grants(&b),
            [
                format!("call {ADDRESSED} exact deny Do the thing"),
                "read /ext/demo/k exact deny Do the thing".into(),
            ]
        );
        assert_eq!(check(&b, "t3", "demo_tool", plain_post())["verdict"], "ask");
        for (n, request, want) in [
            (4, own("read", "/ext/demo/k", "b"), "deny"),
            (5, own_net("b"), "deny"),
            (6, own("read", "/ext/demo/k/below", "a"), "ask"),
            (7, own("read", "/ext/demo/k2", "a"), "ask"),
            (8, own("write", "/ext/demo/k", "a"), "ask"),
        ] {
            let v = check(&b, &format!("t{n}"), "demo_tool", request);
            assert_eq!(v["verdict"], want, "{n}");
        }
    }

    /// Denying the address itself wins over the extension's own permission for it: at once,
    /// with no card, and for a call that already runs.
    #[test]
    fn a_deny_of_the_address_beats_an_own_permission() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        allow(&b, "t1", "demo_tool", own_net("a"), GrantScope::Always);
        let v = check(&b, "t2", "demo_tool", own_net("a"));
        let lease = v["lease"].as_str().unwrap().to_owned();
        standing(&b, Mode::Deny, "/net/https/test.api/");
        assert!(matches!(
            b.authorize(&parsed(plain_post()), None, Some(&lease)),
            Err(crate::broker::CapabilityError::Denied(_))
        ));
        assert_eq!(
            check(&b, "t3", "demo_tool", own_net("a"))["verdict"],
            "deny"
        );
        assert!(b.pending().unwrap().is_empty());
    }

    /// An allow on an extension's paths, however wide, changes nothing for any other root.
    #[test]
    fn an_own_allow_decides_no_other_root() {
        let verdicts = |b: &Arc<Broker>| -> Vec<Value> {
            [
                files_write(),
                json!({"verb": "read", "path": "/fs/files/notes.md"}),
                plain_post(),
                json!({"verb": "read", "path": "/net/https/test.api/v1/do",
                       "args": {"method": "GET", "url": URL}}),
                json!({"verb": "call", "path": "/mcp/demo/items", "args": {}}),
                json!({"verb": "call", "path": "/model/prov-a"}),
                json!({"verb": "call", "path": "/model/demo"}),
                json!({"verb": "call", "path": "/device/notify",
                       "args": {"op": "post", "title": "t", "text": "x"}}),
                json!({"verb": "write", "path": "/ui/surfaces"}),
                json!({"verb": "write", "path": "/schedules/42",
                       "args": {"label": "x", "when": "in 2h"}}),
            ]
            .into_iter()
            .map(|r| check(b, &format!("v-{r}"), "demo_tool", r)["verdict"].clone())
            .collect()
        };
        let plain = tempfile::tempdir().unwrap();
        let before = verdicts(&ext_broker(plain.path()));
        assert_eq!(before.iter().filter(|v| *v == "invalid").count(), 0);
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        for verb in ["read", "write", "call"] {
            let mut r = item("1");
            r["verb"] = json!(verb);
            let wider = ApprovalAnswer::AllowWider(GrantScope::Always);
            answer(&b, verb, "demo_tool", r, wider);
        }
        allow(&b, "net", "demo_tool", own_net("a"), GrantScope::Always);
        assert_eq!(verdicts(&b), before);
    }

    /// Only a card's answer decides an own path: Settings adds none, and the store takes only
    /// what an answer can mean.
    #[test]
    fn a_grant_on_an_own_path_is_only_its_cards_to_make() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        let spec = |verb, path: &str, matching, mode| GrantSpec {
            verb,
            path: crate::broker::path::parse(path).unwrap(),
            matching,
            mode,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        };
        use {Match::*, Mode::*, Verb::*};
        for good in [
            spec(Read, "/ext/demo/k", Exact, Allow),
            spec(Write, "/ext/demo/k", Prefix, Deny),
            spec(Call, ADDRESSED, Exact, Allow),
            spec(Call, ADDRESSED, Exact, Deny),
        ] {
            validate_spec(&good).unwrap();
            assert!(b.admin().set(good).is_err());
        }
        // Every verb means something there, unlike on the other roots.
        for verb in [Read, Write, Call] {
            for (matching, mode) in [
                (Exact, Allow),
                (Prefix, Allow),
                (Exact, Deny),
                (Prefix, Deny),
            ] {
                validate_spec(&spec(verb, "/ext/demo/k", matching, mode)).unwrap();
            }
        }
        for bad in [
            spec(Read, "/ext/demo/k", Exact, Ask),
            spec(Read, "/ext/demo/k", Prefix, Ask),
            spec(Read, "/ext/demo/k", Files, Allow),
            spec(Call, ADDRESSED, Prefix, Allow),
            spec(Call, ADDRESSED, Prefix, Deny),
            spec(Read, ADDRESSED, Exact, Allow),
        ] {
            assert!(validate_spec(&bad).is_err(), "{bad:?}");
        }
    }

    /// Forgetting an extension removes what is below its paths, not a neighbour's.
    #[test]
    fn revoking_an_extension_is_by_owner() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        b.ext_tools()
            .set("demo-other", "1", vec!["third_tool".into()])
            .unwrap();
        allow(&b, "t1", "demo_tool", own_net("a"), GrantScope::Always);
        let wider = ApprovalAnswer::DenyWider(GrantScope::Always);
        answer(&b, "t2", "demo_tool", item("1"), wider);
        let theirs = own("read", "/ext/demo-other/k", "a");
        allow(&b, "t3", "third_tool", theirs, GrantScope::Always);
        b.admin().revoke_extension("demo").unwrap();
        assert_eq!(
            grants(&b),
            ["read /ext/demo-other/k exact allow Do the thing"]
        );
    }

    fn ask_card(b: &Broker, task: &str, request: Value) -> ApprovalId {
        let v = check(b, task, "tool", request);
        assert_eq!(v["verdict"], "ask", "{v}");
        ApprovalId(v["approvalId"].as_str().unwrap().to_owned())
    }

    fn parsed(v: Value) -> Request {
        Request::try_from(serde_json::from_value::<wire::Request>(v).unwrap()).unwrap()
    }

    #[test]
    fn a_deny_grant_beats_a_lasting_allow() {
        let dir = tempfile::tempdir().unwrap();
        let b = broker(dir.path());
        let id = ask_card(&b, "t1", push());
        b.answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
            .unwrap();
        standing(&b, Mode::Deny, "/net/https/com.github/");
        assert_eq!(check(&b, "t2", "git", push())["verdict"], "deny");
    }

    /// A `net` request cannot ask to be asked about apart from the others: that is what an
    /// extension's own path is for.
    #[test]
    fn a_net_request_takes_no_always_ask() {
        for value in [true, false] {
            let mut marked = push();
            marked["args"]["always_ask"] = json!(value);
            let wire: wire::Request = serde_json::from_value(marked).unwrap();
            assert!(Request::try_from(wire).is_err());
        }
    }

    /// No grant for the network covers a request for an extension's own permission, however
    /// broad or narrow, and its card offers no site.
    #[test]
    fn network_grants_never_cover_an_own_path() {
        let dir = tempfile::tempdir().unwrap();
        let b = ext_broker(dir.path());
        standing(&b, Mode::Allow, "/net/https/test.api/");
        standing(&b, Mode::Allow, "/net/https/test.api/v1/do");
        assert_eq!(
            check(&b, "t0", "demo_tool", plain_post())["verdict"],
            "allow"
        );
        assert_eq!(check(&b, "t1", "demo_tool", own_net("a"))["verdict"], "ask");
        let cards = b.pending().unwrap();
        assert_eq!(cards.len(), 1);
        assert!(cards[0].once_allowed && cards[0].always_allowed);
        assert!(!cards[0].site_allowed && cards[0].domain.is_none());
    }
}
