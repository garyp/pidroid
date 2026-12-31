//! The capability broker (spec §7.3): grants, checks and approvals.
//!
//! Rust is the only security boundary. [`Broker::authorize`] matches every host call against
//! the grants stored in `policy.db`; [`Broker::gate`] is flow control for the runtime's
//! `beforeTool` hook and never authorizes a host call by itself.
//!
//! **A live call's host calls ask** (plan 2c, owner answer 4). [`Broker::ask`] authorizes a
//! host call; when that needs the user and the call it names is live, it files the call's
//! approval itself ([`Broker::file_approval`], the same card the gate files) and waits for the
//! answer, then authorizes again. The waiter ends `CapabilityRequired` when the call ends
//! ([`Broker::cancel_task`]) or the runtime closes ([`Broker::release_waiters`]); the approval
//! is kept for a rerun then, unless the call ended. A host call of no call is refused with a
//! notice, as by `authorize`. A host call aborted while it waits (Stop: `broker_abort` of its
//! `abortId`) stops waiting and cancels its card, so an answer can never run it; while the
//! runtime closes ([`Broker::set_closing`]) the card is kept for the rerun. The broker's
//! `policy.db` work for a waiting host call runs on the blocking pool.

mod approvals;
pub mod capability;
pub mod card;
mod clock;
pub mod ext_card;
mod grants;
mod input;
mod job;
mod made;
pub mod path;
pub mod request;
pub mod site;
pub mod wire;

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use tokio::sync::{oneshot, watch};

pub(crate) use approvals::CARD_AGENT_SAYS_CHARS;
pub(crate) use approvals::{ext_of_tool, Deliver, Filed};
pub use approvals::{
    Answered, ApprovalAnswer, ApprovalChannel, ApprovalId, DenyReason, GateVerdict,
    PendingApproval, REQUEST_GRANT,
};
use capability::{default_mode, Defaults, Mode};
#[cfg(any(test, feature = "test-hooks"))]
pub use clock::ManualClock;
pub use clock::{local_day, Clock, SystemClock};
pub use ext_card::{ExtCard, Wider};
use grants::Leases;
pub(crate) use grants::{mode_str, validate_spec, MAX_LABEL_CHARS};
pub use grants::{Grant, GrantAdmin, GrantScope, GrantSpec};
pub(crate) use job::in_job_root;
use job::under_job_root;
pub use job::{JobScope, UserJob, JOB_ROOT, USER_JOB_TOOL};
use path::{Match, Root};
pub use request::{Request, RequestError};

use crate::device::decl;
use crate::egress::{EgressError, PACKAGE_STORE_EXT};
use crate::policy::{AuditEvent, AuditKind, AuditSink, NoticeKind, PolicyError, PolicyStore};

/// A host call's permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authorized {
    /// The grant that allowed it; `None` when a default mode allowed it.
    pub grant_id: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum CapabilityError {
    /// `"<verb> <path>"`: the request asks, and no grant allows this use.
    #[error("CapabilityRequired: {0}")]
    Required(String),
    #[error("CapabilityDenied: {0}")]
    Denied(String),
}

#[derive(Debug, thiserror::Error)]
pub enum BrokerError {
    #[error("unknown approval {0}")]
    UnknownApproval(String),
    #[error("approval {0} already answered")]
    AlreadyAnswered(String),
    /// `Allow(Once)` on a `request_grant` card: the lease would end with that call, unused.
    #[error("approval {0} asks for a lasting grant: allow it always, or deny it")]
    OnceNotAllowed(String),
    #[error("approval {0} not answered yet")]
    Unanswered(String),
    #[error("invalid grant: {0}")]
    InvalidGrant(String),
    #[error(transparent)]
    Policy(#[from] PolicyError),
}

/// How long a lease (a `once` approval, ruling O9) lasts at most after its gate lets the tool
/// call run: 10 minutes.
pub const LEASE_MS: u64 = 600_000;
/// How long a [`Match::Files`] lease lasts after its call starts, if the call has not ended
/// first: long enough that no operation asks twice for its folder.
pub const FOLDER_LEASE_MS: u64 = 24 * 60 * 60 * 1000;

/// Why a host call waiting on a card ([`Broker::ask`]) got no answer: its call ended, or the
/// runtime closed.
pub const ENDED_BEFORE_ANSWER: &str = "the call ended before the user answered";

/// Why a host call waiting on a card stopped: it was aborted (`broker_abort`).
pub const ABORTED_BEFORE_ANSWER: &str = "the call was aborted before the user answered";

/// Most aborts kept for host calls that have not registered yet ([`Broker::abort_host_call`]).
const MAX_EARLY_ABORTS: usize = 256;

/// Longest `abortId` accepted.
const MAX_ABORT_ID: usize = 64;

/// Most `CapabilityRequired` notices a local day; one `CapabilityOverflow` notice stands for
/// the rest.
pub const MAX_CAPABILITY_NOTICES: usize = 50;

/// What a card shows besides its request, stored with it when it is filed
/// ([`Broker::file_approval`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct CardExtras {
    /// The picker of a request on a source with choices (design "The generic picker"); `None`
    /// on every other card.
    pub choices: Option<Picker>,
    /// Lines Rust wrote about the request, shown under its line. Nothing a caller said goes in
    /// them unchecked.
    pub note: Vec<String>,
}

/// One item a source with choices lists for its picker, as Rust's own call to the source's
/// choices op found it (design "The generic picker"; [`ChoiceSource`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The item's id (a decimal id), which its grant path names.
    pub id: String,
    /// The option's title on the card: `<label> · <detail>` or `<label>`, or the id when both
    /// are empty (Values "Option title"); one line, cut, card-safe.
    pub title: String,
    /// The label part alone, which an item grant carries as its `label` (B21); the id when it
    /// is empty.
    pub label: String,
    /// Whether the declaration's `preselect` rule ticks it by default.
    pub preselected: bool,
}

/// Lists the items of a source with choices by calling its choices op on the device
/// ([`crate::device::choices::DeviceChoices`]). Blocks; called on a blocking thread.
pub trait ChoiceSource: Send + Sync {
    /// The items of source `source` (its root, `/device/<name>`). `Err` holds the failure as a
    /// device error's host text ([`crate::device::DeviceError::to_host_error`]).
    fn list(&self, source: &str) -> Result<Vec<Choice>, String>;
}

/// A picker card's choices (design "The data format"): an MCP form-elicitation request schema
/// with one multi-select property `items` of the uncovered items (B13), and the covered items
/// beside it, which the card shows ticked and disabled (B34). Rust writes every string.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Picker {
    /// The picker's heading (the declaration's `choices.title`), also the schema's
    /// `items.title`.
    pub title: String,
    /// The elicitation schema ([`crate::device::choices::elicitation_schema`]).
    pub schema: serde_json::Value,
    pub covered: Vec<Covered>,
}

/// An item an allow grant already covers, listed on a picker card beside its schema.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Covered {
    pub id: String,
    /// The option's title, as in the schema.
    pub title: String,
    /// The covering grant's scope as the card says it: `Allowed · Always`, `Allowed · 1 hour`,
    /// `Allowed · This conversation` (Copy), or `Allowed · Once` for this call's own lease.
    pub scope: String,
}

impl Picker {
    /// The ids the schema offers (its `items.anyOf` consts), in order.
    pub fn offered(&self) -> Vec<&str> {
        self.schema
            .pointer("/properties/items/items/anyOf")
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|o| o.get("const").and_then(serde_json::Value::as_str))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The ids the schema ticks by default (its `items.default`).
    pub fn ticked(&self) -> Vec<&str> {
        self.schema
            .pointer("/properties/items/default")
            .and_then(serde_json::Value::as_array)
            .map(|a| a.iter().filter_map(serde_json::Value::as_str).collect())
            .unwrap_or_default()
    }

    /// The most items one answer may pick (the schema's `items.maxItems`).
    pub fn max_pick(&self) -> usize {
        self.schema
            .pointer("/properties/items/maxItems")
            .and_then(serde_json::Value::as_u64)
            .map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX))
    }

    /// Offered item `id`'s option title and grant label, when the schema offers it.
    pub fn option(&self, id: &str) -> Option<(String, String)> {
        let opts = self
            .schema
            .pointer("/properties/items/items/anyOf")?
            .as_array()?;
        let o = opts
            .iter()
            .find(|o| o.get("const").and_then(serde_json::Value::as_str) == Some(id))?;
        let title = o.get("title")?.as_str()?.to_owned();
        let label = o
            .get(crate::device::choices::LABEL_KEY)
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| title.clone(), str::to_owned);
        Some((title, label))
    }
}

/// What [`Broker::grant_from_notice`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoticeGrant {
    /// The grant's id; the notice is dismissed.
    Granted(i64),
    /// Nothing changed, for this reason.
    Refused(String),
}

pub struct Broker {
    /// What each live tool call has created in the VFS.
    pub(crate) made: made::Made,
    policy: Arc<PolicyStore>,
    defaults: Defaults,
    clock: Arc<dyn Clock>,
    /// Bumped when an approval is created, answered or cancelled ([`Broker::subscribe`]).
    changes: watch::Sender<u64>,
    /// The live lease tokens ([`GateVerdict::Allow`]), in memory only: a token names its task
    /// until [`Broker::cancel_task`].
    leases: Mutex<LeaseTokens>,
    /// The requests of each live tool call its gate let run that stand for a plain one the call
    /// then makes ([`stands_for`]), in memory only: see [`Broker::stand_in_allows`].
    stand_ins: Mutex<HashMap<String, Vec<Request>>>,
    /// Host calls waiting on a card ([`Broker::ask`]), in memory only.
    waiters: Mutex<Waiters>,
    /// The tasks of [`Broker::waiters`], sorted ([`Broker::waiting_tasks`]).
    waiting: watch::Sender<Vec<String>>,
    /// The abort switches of host calls that may wait ([`Broker::watch_abort`]).
    aborts: Mutex<Aborts>,
    /// The runtime is closing ([`Broker::set_closing`]): an aborted wait keeps its card.
    closing: AtomicBool,
    /// What lists a choices source's items for its picker ([`Broker::set_choices`], P9).
    choices: std::sync::RwLock<Option<Arc<dyn ChoiceSource>>>,
    /// Which extension owns each tool ([`Broker::set_ext_tools`]).
    ext_tools: std::sync::RwLock<crate::ext::ExtTools>,
    /// How often an extension's permissions began to be forgotten ([`Broker::forgetting_extension`]).
    forgets: std::sync::atomic::AtomicU64,
    /// Test-only: runs once, between a `broker_check` resolving its tool's extension and its gate.
    #[cfg(test)]
    before_gate: Mutex<Option<fn(&Broker)>>,
    /// The extension runs routed to the runtime and the tasks they are bound to
    /// ([`crate::ui_runs`]), in memory only.
    runs: crate::ui_runs::RunRoutes,
}

/// Abort id → switch, and the ids aborted before their host call registered.
#[derive(Default)]
struct Aborts {
    by_id: HashMap<String, watch::Sender<bool>>,
    early: VecDeque<String>,
}

/// The abort switch of one host call ([`Broker::watch_abort`]); unregistered when dropped.
pub(crate) struct AbortWatch {
    broker: Arc<Broker>,
    id: Option<String>,
    rx: Option<watch::Receiver<bool>>,
}

impl AbortWatch {
    /// Whether the host call was aborted.
    pub(crate) fn is_aborted(&self) -> bool {
        self.rx.as_ref().is_some_and(|rx| *rx.borrow())
    }

    /// Resolves when the host call is aborted; never without an abort id.
    pub(crate) async fn aborted(&mut self) {
        match self.rx.as_mut() {
            Some(rx) => {
                if rx.wait_for(|a| *a).await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
            None => std::future::pending().await,
        }
    }
}

impl Drop for AbortWatch {
    fn drop(&mut self) {
        if let Some(id) = &self.id {
            self.broker.lock_aborts().by_id.remove(id);
        }
    }
}

/// Runs `f` on the blocking pool: `policy.db` work off the runtime's async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("broker task failed: {e}"))
}

/// The tool call a lease token names: its task, the tool it calls (the card's), and the
/// conversation it runs in and that conversation's thread root, as its gate reported them
/// (design "Conversation attribution"; `None` for no conversation, P10). Every host call
/// presenting the token is attributed to `thread`.
#[derive(Debug, Clone)]
pub(crate) struct LiveCall {
    pub task: String,
    pub tool: String,
    pub conversation: Option<String>,
    pub thread: Option<String>,
    /// The scope of a user job ([`job`]), which alone decides such a call.
    pub job: Option<Arc<job::JobScope>>,
}

impl LiveCall {
    /// The call's conversation and thread, for an audit row or a card.
    pub(crate) fn attribution(&self) -> Attribution {
        Attribution {
            conversation: self.conversation.clone(),
            thread: self.thread.clone(),
        }
    }
}

/// The conversation a call runs in and its thread root, as stored on its cards and audit rows;
/// both `None` for a call of no conversation (P10).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Attribution {
    pub conversation: Option<String>,
    pub thread: Option<String>,
}

/// Lease token → call, and the reverse index for [`Broker::cancel_task`].
#[derive(Default)]
struct LeaseTokens {
    by_token: HashMap<String, LiveCall>,
    by_task: HashMap<String, String>,
    /// What each call that reported its input is bound to ([`input`]), from its first gate,
    /// before it has a token.
    inputs: HashMap<String, input::BoundInput>,
}

/// The host calls waiting on a card, by a key of their own.
#[derive(Default)]
struct Waiters {
    next: u64,
    by_key: HashMap<u64, Waiter>,
}

/// One host call waiting on approval `approval` of task `task`.
struct Waiter {
    task: String,
    approval: ApprovalId,
    wake: oneshot::Sender<Woken>,
}

/// Why a waiter woke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Woken {
    /// Its approval was answered.
    Answered,
    /// Its call ended, or the runtime closed.
    Ended,
}

/// Removes its waiter when the waiting future is dropped (an abort).
struct WaitGuard<'a> {
    broker: &'a Broker,
    key: u64,
}

impl Drop for WaitGuard<'_> {
    fn drop(&mut self) {
        let removed = self.broker.lock_waiters().by_key.remove(&self.key);
        if removed.is_some() {
            self.broker.waiting_changed();
        }
    }
}

/// One synchronous pass of [`Broker::ask`].
pub(crate) enum AskPass {
    /// Refused: no wait helps.
    Refused(CapabilityError),
    /// Wait for the answer to this approval, then authorize again.
    Wait(ApprovalId),
}

impl Broker {
    pub fn new(policy: Arc<PolicyStore>, defaults: Defaults, clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self {
            made: Default::default(),
            runs: crate::ui_runs::RunRoutes::new(policy.clone()),
            policy,
            defaults,
            clock,
            changes: watch::Sender::new(0),
            leases: Mutex::default(),
            stand_ins: Mutex::default(),
            waiters: Mutex::default(),
            waiting: watch::Sender::new(Vec::new()),
            aborts: Mutex::default(),
            closing: AtomicBool::new(false),
            choices: std::sync::RwLock::default(),
            ext_tools: std::sync::RwLock::default(),
            forgets: Default::default(),
            #[cfg(test)]
            before_gate: Mutex::default(),
        })
    }

    /// Sets which extension owns each tool: the agent's record of the loaded extensions, set
    /// when it builds the host functions. It decides whose own paths (`/ext/<extension>/…`) a
    /// call may ask for; until it is set, only a built-in's tools and extension runs have any.
    pub fn set_ext_tools(&self, tools: crate::ext::ExtTools) {
        *self.ext_tools.write().unwrap_or_else(|e| e.into_inner()) = tools;
    }

    /// Says that an extension's cards and permissions are about to be removed, after its tools stopped being its.
    /// A gate that resolved an extension before this call files no card for one of its own, so none can outlive
    /// the removal; one whose card is already filed is seen by whoever lists the waiting cards next.
    pub(crate) fn forgetting_extension(&self) {
        self.forgets.fetch_add(1, Ordering::SeqCst);
    }

    fn ext_tools(&self) -> crate::ext::ExtTools {
        self.ext_tools
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The extension runs' routes ([`crate::ui_runs`]): `broker_check` binds a run's lease
    /// through them.
    pub fn runs(&self) -> &crate::ui_runs::RunRoutes {
        &self.runs
    }

    /// Sets what lists a choices source's items (P9): the agent's device, set when it builds
    /// the device host. Until it is set, a request that needs a picker fails `unsupported`.
    pub fn set_choices(&self, source: Arc<dyn ChoiceSource>) {
        *self.choices.write().unwrap_or_else(|e| e.into_inner()) = Some(source);
    }

    /// Sets the tools of MCP server `server` that its last `tools/list` answer marked
    /// `readOnlyHint: true` (and whose "Ask before every tool" is off): their `mcp:` requests
    /// default to allow. Replaces the server's earlier set (plan 2e decision 2).
    pub fn set_mcp_read_only(&self, server: &str, tools: Vec<String>) {
        let mut set = self.read_only_mcp();
        set.retain(|(s, _)| s != server);
        set.extend(tools.into_iter().map(|t| (server.to_owned(), t)));
    }

    /// Replaces the usable model providers whole (C19): `model:<p>` is allowed for exactly
    /// these from the next check on.
    pub fn set_model_providers(&self, providers: Vec<String>) {
        *self
            .defaults
            .model_providers
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Arc::new(providers);
    }

    /// The usable model providers now ([`Defaults::model_providers`]).
    pub fn model_providers(&self) -> Arc<Vec<String>> {
        self.defaults.model_providers()
    }

    /// Forgets MCP server `server`'s read-only tools: its `mcp:` requests ask again.
    pub fn forget_mcp(&self, server: &str) {
        self.read_only_mcp().retain(|(s, _)| s != server);
    }

    fn read_only_mcp(&self) -> std::sync::RwLockWriteGuard<'_, Vec<(String, String)>> {
        self.defaults
            .read_only_mcp_tools
            .write()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn lock_leases(&self) -> std::sync::MutexGuard<'_, LeaseTokens> {
        self.leases.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The task of the live tool call `call` names, by its lease token.
    pub(crate) fn call_task(&self, call: Option<&str>) -> Option<String> {
        call.and_then(|t| self.lease_task(t))
    }

    /// A counter bumped whenever the pending approvals change: an approval is created,
    /// answered or cancelled. The value means nothing; read [`Broker::pending`] on a change.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Bumps the [`Broker::subscribe`] counter.
    fn changed(&self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// The mode that applies to `req` now, for a host call of the tool call lease token `call`
    /// names, whose live leases count, attributed to that call's thread. Consumes nothing; a
    /// storage error is `Deny`.
    pub fn check(&self, req: &Request, call: Option<&str>) -> Mode {
        let live = call.and_then(|t| self.lease_call(t));
        if let Some(job) = live.as_ref().and_then(|c| c.job.as_ref()) {
            return match self.decide_job(job, req) {
                Ok(_) => Mode::Allow,
                Err(_) => Mode::Deny,
            };
        }
        let leases = live
            .as_ref()
            .map_or(Leases::None, |c| Leases::Opened(&c.task));
        let thread = live.as_ref().and_then(|c| c.thread.as_deref());
        self.policy
            .with_tx(|tx| {
                let (mode, _) = self.evaluate(tx, req, leases, thread, false)?;
                let stand_in = match (&live, mode) {
                    (Some(c), Mode::Ask) => {
                        self.stand_in_allows(tx, req, &c.task, thread, false)?
                    }
                    _ => None,
                };
                Ok(stand_in.map_or(mode, |g| g.mode))
            })
            .unwrap_or_else(|e| {
                log::error!(target: "pidroid::broker", "check failed closed: {e}");
                Mode::Deny
            })
    }

    /// Authorizes one host call of the tool call lease token `call` names (`None` when it
    /// names none). `call` is the token [`Broker::gate`] returned with `Allow`, never a task
    /// id: an unknown or ended token names no call, so code that only knows a task id gets no
    /// lease. Consumes nothing: a lease of the call covers each of its matching host calls
    /// while it is live (ruling O9). A refusal is audited. Only a refusal for no live tool
    /// call (`call` names no task) adds a `CapabilityRequired` notice ([`Broker::refused`]:
    /// one per local day per capability, or per path for `fs`): a live call has its own card
    /// to ask on, and gets the refusal back. The host call is attributed to the call's thread
    /// (its `conversation` grants count, and the audit row names it); without a live call it
    /// has none.
    pub fn authorize(
        &self,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
    ) -> Result<Authorized, CapabilityError> {
        let live = call.and_then(|t| self.lease_call(t));
        match self.decide(req, live.as_ref(), None) {
            Ok(auth) => Ok(auth),
            Err(deny) => Err(self.refusal(req, deny, ext, live.as_ref())),
        }
    }

    /// Whether `req` is allowed now for a host call of no tool call, with no side effect.
    pub(crate) fn allows(&self, req: &Request) -> bool {
        self.decide(req, None, None).is_ok()
    }

    /// The decision on host call `req` of tool call `call` (its opened leases count, and the
    /// `conversation` grants of its thread), with no side effect: `Ok` when allowed, else
    /// `Err(None)` when it asks, or `Err(Some(reason))` when it is denied (a deny grant, or the
    /// default; a storage error is the default's deny).
    /// `pin`: `req` is a redirect hop pinned to that address (no `Subdomains` grant applies,
    /// [`Broker::evaluate`]). A local-network hop (`local`) is allowed only by the opened
    /// lease that an `Allow(Once)` answer to this task's local-network card for exactly `req`
    /// minted; no other grant or lease counts, and a deny still wins.
    fn decide(
        &self,
        req: &Request,
        call: Option<&LiveCall>,
        pin: Option<HopPin>,
    ) -> Result<Authorized, Option<DenyReason>> {
        if let Some(job) = call.and_then(|c| c.job.as_ref()) {
            return self.decide_job(job, req).map_err(Some);
        }
        let now = self.clock.now_ms() as i64;
        let (local, pinned) = (pin.is_some_and(|p| p.local), pin.is_some());
        let task = call.map(|c| c.task.as_str());
        let thread = call.and_then(|c| c.thread.as_deref());
        let decided = self.policy.with_tx(|tx| {
            if !local {
                let leases = task.map_or(Leases::None, Leases::Opened);
                let (mut mode, mut grant) = self.evaluate(tx, req, leases, thread, pinned)?;
                if let (Mode::Ask, Some(task)) = (mode, task) {
                    if let Some(g) = self.stand_in_allows(tx, req, task, thread, pinned)? {
                        (mode, grant) = (g.mode, Some(g));
                    }
                }
                return Ok((mode, grant.map(|g| (g.id, g.is_lease()))));
            }
            if let (Mode::Deny, grant) = self.evaluate(tx, req, Leases::None, thread, true)? {
                return Ok((Mode::Deny, grant.map(|g| (g.id, g.is_lease()))));
            }
            let Some(task) = task else {
                return Ok((Mode::Ask, None));
            };
            let lease: Option<i64> = tx
                .query_row(
                    "SELECT g.id FROM grants g JOIN approvals a ON g.approval = a.id \
                     WHERE a.task_id = ?1 AND a.request_json = ?2 AND a.local_network = 1 \
                     AND a.answer = 'allow' AND g.scope = 'once' AND g.consumed = 0 \
                     AND g.expires_ms IS NOT NULL AND g.expires_ms > ?3 \
                     ORDER BY g.id DESC LIMIT 1",
                    rusqlite::params![task, req.to_json(), now],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(match lease {
                Some(id) => (Mode::Allow, Some((id, true))),
                None => (Mode::Ask, None),
            })
        });
        match decided {
            Ok((Mode::Allow, grant)) => Ok(Authorized {
                grant_id: grant.map(|g| g.0),
            }),
            // A deny lease is a Deny answer's (P12): the user denied it on the card.
            Ok((Mode::Deny, Some((_, true)))) => Err(Some(DenyReason::Answer)),
            Ok((Mode::Deny, Some(_))) => Err(Some(DenyReason::Grant)),
            Ok((Mode::Deny, None)) => Err(Some(DenyReason::Default)),
            Ok(_) => Err(None),
            Err(e) => {
                log::error!(target: "pidroid::broker", "authorize failed closed: {e}");
                Err(Some(DenyReason::Default))
            }
        }
    }

    /// Keeps the requests among `reqs`, which the gate of tool call `task` let run, that stand
    /// for a plain one ([`stands_for`]).
    fn remember_stand_ins(&self, task: &str, reqs: &[Request]) {
        let stand_ins: Vec<Request> = reqs
            .iter()
            .filter(|r| r.lets_run().is_some())
            .cloned()
            .collect();
        if stand_ins.is_empty() {
            return;
        }
        self.stand_ins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task.to_owned(), stand_ins);
    }

    /// The grant under which tool call `task` makes the plain request `req`: one that still
    /// allows a request of the call's gate that stands for it ([`stands_for`]), lasting or an
    /// opened lease of the call.
    fn stand_in_allows(
        &self,
        c: &Connection,
        req: &Request,
        task: &str,
        thread: Option<&str>,
        pinned: bool,
    ) -> Result<Option<Grant>, PolicyError> {
        let stand_ins: Vec<Request> = self
            .stand_ins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(task)
            .cloned()
            .unwrap_or_default();
        for s in stand_ins.iter().filter(|s| stands_for(s, req)) {
            if let (Mode::Allow, Some(g)) =
                self.evaluate(c, s, Leases::Opened(task), thread, pinned)?
            {
                return Ok(Some(g));
            }
        }
        Ok(None)
    }

    /// Records the audit row of a package look-up that `auth` permitted, naming the grant it rests on and the
    /// approval whose answer minted that grant.
    pub(crate) fn audit_look_up(
        &self,
        auth: &Authorized,
        call: Option<&str>,
    ) -> Result<(), PolicyError> {
        let grant = match auth.grant_id {
            Some(id) => self.grant_by_id(id)?,
            None => None,
        };
        let at = call
            .and_then(|token| self.lease_call(token))
            .map(|live| live.attribution())
            .unwrap_or_default();
        self.audit(AuditEvent {
            ext: Some(PACKAGE_STORE_EXT.to_owned()),
            kind: AuditKind::PackageLookUp {
                grant: auth.grant_id,
                approval: grant.and_then(|g| g.approval).map(|id| id.0),
                conversation: at.conversation,
                thread: at.thread,
            },
        });
        Ok(())
    }

    /// [`Broker::authorize`] that asks (owner answer 4): a host call of the tool call lease
    /// token `call` names that would be refused without a deny files that call's approval for
    /// exactly `req` ([`Broker::file_approval`], under the tool recorded with the token), waits
    /// for the user's answer, and authorizes again: an `Allow` answer's `once` lease is opened
    /// then, so its [`LEASE_MS`] start when the request proceeds.
    /// - A deny (an answer, a grant or a default) is `CapabilityDenied`.
    /// - [`Filed::Full`], or no live call, is `CapabilityRequired`; only the no-call refusal adds
    ///   an Inbox notice, as `authorize`.
    /// - After one wait, the request is decided once more and never files another card: a
    ///   request still not allowed is `CapabilityRequired`.
    /// - The wait ends `CapabilityRequired: `[`ENDED_BEFORE_ANSWER`] on [`Broker::cancel_task`]
    ///   and [`Broker::release_waiters`]. Dropping the future ends the wait; the approval stays
    ///   pending for a rerun of the call, whose identical request finds it.
    ///
    /// `pin`: the redirect hop's pin, as egress found it (see [`Broker::gate`] for local hops);
    /// a new approval stores it. The `policy.db` work runs on the blocking pool.
    pub async fn ask(
        self: &Arc<Self>,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
        pin: Option<HopPin>,
    ) -> Result<Authorized, CapabilityError> {
        self.ask_until(req, ext, call, pin, None).await
    }

    /// [`Broker::ask`] for a host call with abort id `abort` (its `abortId`): when
    /// [`Broker::abort_host_call`] names it while it waits, the wait ends
    /// `CapabilityRequired: `[`ABORTED_BEFORE_ANSWER`] and its card is cancelled
    /// ([`Broker::abandon`]), so a later answer runs nothing.
    pub(crate) async fn ask_until(
        self: &Arc<Self>,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
        pin: Option<HopPin>,
        abort: Option<&str>,
    ) -> Result<Authorized, CapabilityError> {
        let aborted = self.watch_abort(abort);
        self.ask_watching(req, ext, call, pin, aborted, CardExtras::default())
            .await
    }

    /// [`Broker::ask`] for a host call that `aborted` aborts (egress: the fetch's
    /// `fetch_abort`, [`Broker::abort_watch`]): when it fires while the host call waits, the
    /// wait ends `CapabilityRequired: `[`ABORTED_BEFORE_ANSWER`] and its card is cancelled
    /// ([`Broker::abandon`]: kept while the runtime closes, for the call's rerun). A card it
    /// files carries `extras`.
    pub(crate) async fn ask_watching(
        self: &Arc<Self>,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
        pin: Option<HopPin>,
        mut aborted: AbortWatch,
        extras: CardExtras,
    ) -> Result<Authorized, CapabilityError> {
        let mut may_file = true;
        loop {
            if aborted.is_aborted() {
                return Err(CapabilityError::Required(ABORTED_BEFORE_ANSWER.into()));
            }
            let pass = {
                let b = self.clone();
                let (req, ext, call, extras) = (
                    req.clone(),
                    ext.map(str::to_owned),
                    call.map(str::to_owned),
                    extras.clone(),
                );
                blocking(move || {
                    b.ask_pass(
                        &req,
                        ext.as_deref(),
                        call.as_deref(),
                        pin,
                        may_file,
                        &extras,
                    )
                })
                .await
                .map_err(CapabilityError::Denied)?
            };
            match pass {
                Ok(auth) => return Ok(auth),
                Err(AskPass::Refused(e)) => return Err(e),
                Err(AskPass::Wait(id)) => {
                    self.wait_or_abort(&id, &mut aborted).await?;
                    may_file = false;
                    if extras.choices.is_some() {
                        let b = self.clone();
                        let (req, call) = (req.clone(), call.map(str::to_owned));
                        let picked = blocking(move || b.picked_items(&id, &req, call.as_deref()))
                            .await
                            .map_err(CapabilityError::Denied)?;
                        if picked.is_some() {
                            return Ok(Authorized { grant_id: None });
                        }
                    }
                }
            }
        }
    }

    /// [`Broker::ask_until`] for a request on a source with choices (design "The generic
    /// picker"): a card it files carries `picker` ([`Broker::picker_for`]). Its answer
    /// ([`Broker::answer_picked`], or a plain Allow of the ticked items) mints one grant per
    /// item. After a pick the request may still ask (a partial pick): it is authorized then,
    /// and runs on the items it names that are covered now ([`Broker::covered_items`], which
    /// the caller reads; none is `none_allowed`).
    pub async fn ask_with_choices(
        self: &Arc<Self>,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
        abort: Option<&str>,
        picker: Picker,
    ) -> Result<Authorized, CapabilityError> {
        let aborted = self.watch_abort(abort);
        let extras = CardExtras {
            choices: Some(picker),
            ..CardExtras::default()
        };
        self.ask_watching(req, ext, call, None, aborted, extras)
            .await
    }

    /// After picker card `id` was answered: when request `req` of call `call` still asks (a
    /// partial pick, or a pick of other items) and the answer was an allow, the items it names
    /// that are covered now (the answer's item grants intersected with the request, and any
    /// named item covered before), which may be none. `None` when the request is decided
    /// without it (allowed, or denied: a deny still wins), or the card was not answered allow.
    fn picked_items(
        &self,
        id: &ApprovalId,
        req: &Request,
        call: Option<&str>,
    ) -> Option<Vec<String>> {
        let live = call.and_then(|t| self.lease_call(t))?;
        if !matches!(self.decide(req, Some(&live), None), Err(None)) {
            return None;
        }
        let picked = self.policy.with_tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT answer = 'allow' AND choices IS NOT NULL FROM approvals WHERE id = ?1",
                    [&id.0],
                    |r| r.get::<_, Option<bool>>(0),
                )
                .optional()?
                .flatten())
        });
        match picked {
            Ok(Some(true)) => self.covered_items(req, Some(&live)).ok(),
            Ok(_) => None,
            Err(e) => {
                log::error!(target: "pidroid::broker", "reading a picker answer failed: {e}");
                None
            }
        }
    }

    /// Step 2 of the device flow for request `req` on a source with choices, of the call `call`
    /// names (design "Host functions" 2, "When it appears"): allowed, it runs on the items
    /// covered now; a deny is refused; with no live call it is `CapabilityRequired` (and no
    /// notice: the picker is the only way to grant it, P19); a picker this call answered allow
    /// for exactly `req` (at its gate) runs it on what is covered now; otherwise Rust lists the
    /// choices, asks on a picker card ([`Broker::ask_with_choices`]) and runs on the items
    /// covered after the answer. No item left is `none_allowed` with the named items.
    pub(crate) async fn authorize_items(
        self: &Arc<Self>,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
        abort: Option<&str>,
    ) -> ItemsAuth {
        use crate::device::DeviceError;
        let pass = {
            let b = self.clone();
            let (req, ext, call) = (req.clone(), ext.map(str::to_owned), call.map(str::to_owned));
            blocking(move || b.items_pass(&req, ext.as_deref(), call.as_deref())).await
        };
        let picker = match pass {
            Err(e) => return ItemsAuth::Failed(DeviceError::failed(&e)),
            Ok(Err(done)) => return done,
            Ok(Ok(picker)) => picker,
        };
        if let Err(e) = self.ask_with_choices(req, ext, call, abort, picker).await {
            return ItemsAuth::Refused(e);
        }
        let b = self.clone();
        let (req, call) = (req.clone(), call.map(str::to_owned));
        blocking(move || {
            let live = call.as_deref().and_then(|t| b.lease_call(t));
            b.items_now(&req, live.as_ref())
        })
        .await
        .unwrap_or_else(|e| ItemsAuth::Failed(DeviceError::failed(&e)))
    }

    /// The first, blocking part of [`Broker::authorize_items`]: `Ok` with the picker to ask on,
    /// or `Err` with the outcome.
    fn items_pass(
        &self,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
    ) -> Result<Picker, ItemsAuth> {
        let live = call.and_then(|t| self.lease_call(t));
        match self.decide(req, live.as_ref(), None) {
            Ok(_) => return Err(self.items_now(req, live.as_ref())),
            Err(Some(reason)) => {
                return Err(ItemsAuth::Refused(self.refusal(
                    req,
                    Some(reason),
                    ext,
                    live.as_ref(),
                )))
            }
            Err(None) => {}
        }
        let Some(live) = live else {
            return Err(ItemsAuth::Refused(self.refusal(req, None, ext, None)));
        };
        match self
            .policy
            .with_tx(|tx| answered_picker(tx, &live.task, req))
        {
            Ok(true) => return Err(self.items_now(req, Some(&live))),
            Ok(false) => {}
            Err(e) => {
                return Err(ItemsAuth::Failed(crate::device::DeviceError::failed(
                    &e.to_string(),
                )))
            }
        }
        match self.picker_or_covered(req, Leases::Opened(&live.task), live.thread.as_deref()) {
            Ok(Some(picker)) => Ok(picker),
            Ok(None) => Err(self.items_now(req, Some(&live))),
            Err(e) => Err(ItemsAuth::Failed(e)),
        }
    }

    /// The items `req` of `call` runs on now ([`Broker::covered_items`]); none is
    /// `none_allowed` with the items it names.
    fn items_now(&self, req: &Request, call: Option<&LiveCall>) -> ItemsAuth {
        use crate::device::DeviceError;
        match self.covered_items(req, call) {
            Ok(ids) if ids.is_empty() => ItemsAuth::Failed(DeviceError::NoneAllowed {
                items: items_request(req).and_then(|i| i.named).unwrap_or_default(),
            }),
            Ok(ids) => ItemsAuth::Runs(ids),
            Err(e) => ItemsAuth::Failed(DeviceError::failed(&e.to_string())),
        }
    }

    /// One pass of [`Broker::ask`], with no wait: authorized, refused, or the approval to wait
    /// on (filed now, or already pending). For the VFS, which checks inside blocking work.
    /// `may_file`: false after a wait in the same host call, when a request still not allowed
    /// is refused `CapabilityRequired` (no notice) instead of filing a card nothing waits on.
    /// A card it files carries `extras`.
    pub(crate) fn ask_pass(
        &self,
        req: &Request,
        ext: Option<&str>,
        call: Option<&str>,
        pin: Option<HopPin>,
        may_file: bool,
        extras: &CardExtras,
    ) -> Result<Authorized, AskPass> {
        let live = call.and_then(|t| self.lease_call(t));
        let refused = |deny: Option<DenyReason>| {
            AskPass::Refused(self.refusal(req, deny, ext, live.as_ref()))
        };
        match self.decide(req, live.as_ref(), pin) {
            Ok(auth) => return Ok(auth),
            Err(Some(reason)) => return Err(refused(Some(reason))),
            Err(None) => {}
        }
        let Some(call) = live.as_ref() else {
            return Err(refused(None));
        };
        if !may_file {
            // Decided once more after a wait: a deny answer to the card is `CapabilityDenied`.
            let denied = self
                .policy
                .with_tx(|tx| self.denied_now(tx, call, req, pin))
                .unwrap_or(Some(DenyReason::Default));
            return Err(refused(denied));
        }
        let filed = self
            .policy
            .with_tx(|tx| self.file_approval(tx, call, req, pin, None, extras));
        match filed {
            Ok(Filed::Runs) => self.decide(req, Some(call), pin).map_err(refused),
            Ok(Filed::Denied(reason)) => Err(refused(Some(reason))),
            Ok(Filed::Full) => Err(refused(None)),
            Ok(Filed::Pending { id, created }) => {
                if created {
                    self.filed(vec![(id.clone(), req.clone())], ext, call.attribution());
                }
                Err(AskPass::Wait(id))
            }
            Err(e) => {
                log::error!(target: "pidroid::broker", "filing an approval failed closed: {e}");
                Err(refused(Some(DenyReason::Default)))
            }
        }
    }

    /// [`Broker::wait_answer`], ended early when `aborted` fires: then the card is abandoned
    /// ([`Broker::abandon`]) and the wait fails `CapabilityRequired:
    /// `[`ABORTED_BEFORE_ANSWER`]. An abort wins over an answer that arrives at the same time.
    pub(crate) async fn wait_or_abort(
        self: &Arc<Self>,
        id: &ApprovalId,
        aborted: &mut AbortWatch,
    ) -> Result<(), CapabilityError> {
        let waited = {
            let wait = self.wait_answer(id);
            tokio::pin!(wait);
            tokio::select! {
                biased;
                () = aborted.aborted() => None,
                r = &mut wait => Some(r),
            }
        };
        match waited {
            Some(r) => r,
            None => {
                let (b, id) = (self.clone(), id.clone());
                let _ = blocking(move || b.abandon(&id)).await;
                Err(CapabilityError::Required(ABORTED_BEFORE_ANSWER.into()))
            }
        }
    }

    /// Waits for the answer to approval `id` (one of a live call's, filed by
    /// [`Broker::ask_pass`]), then opens the `once` lease an allow minted: `Ok` once it is
    /// answered (allow or deny; authorizing again decides), `CapabilityRequired:
    /// `[`ENDED_BEFORE_ANSWER`] when its call ended, it was cancelled, or the runtime closed.
    /// Counted in [`Broker::waiting_tasks`] while it waits; dropping the future stops waiting.
    pub(crate) async fn wait_answer(
        self: &Arc<Self>,
        id: &ApprovalId,
    ) -> Result<(), CapabilityError> {
        let ended = || CapabilityError::Required(ENDED_BEFORE_ANSWER.into());
        let read = || {
            let (b, id) = (self.clone(), id.clone());
            blocking(move || {
                b.policy.with_tx(|tx| {
                    Ok(tx
                        .query_row(
                            "SELECT task_id, answer FROM approvals WHERE id = ?1",
                            [&id.0],
                            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
                        )
                        .optional()?)
                })
            })
        };
        let Some((task, _)) = read().await.map_err(|_| ended())?.map_err(|_| ended())? else {
            return Err(ended());
        };
        // Registered before the answer is read, so an answer stored in between wakes it.
        let (tx, rx) = oneshot::channel();
        let key = {
            let mut w = self.lock_waiters();
            w.next += 1;
            let key = w.next;
            w.by_key.insert(
                key,
                Waiter {
                    task,
                    approval: id.clone(),
                    wake: tx,
                },
            );
            key
        };
        let guard = WaitGuard { broker: self, key };
        self.waiting_changed();
        let answer = read()
            .await
            .map_err(|_| ended())?
            .map_err(|_| ended())?
            .and_then(|r| r.1);
        let woken = match answer.as_deref() {
            Some("allow" | "deny") => Woken::Answered,
            Some(_) => Woken::Ended,
            None => rx.await.unwrap_or(Woken::Ended),
        };
        drop(guard);
        if woken == Woken::Ended {
            return Err(ended());
        }
        let now = self.clock.now_ms();
        let (b, id) = (self.clone(), id.clone());
        blocking(move || {
            b.policy
                .with_tx(|tx| {
                    tx.execute(
                        "UPDATE grants SET expires_ms = CASE match_kind WHEN 'files' THEN ?3 \
                     ELSE ?2 END WHERE approval = ?1 AND scope = 'once' \
                     AND expires_ms IS NULL AND consumed = 0",
                        rusqlite::params![
                            id.0,
                            (now + LEASE_MS) as i64,
                            (now + FOLDER_LEASE_MS) as i64
                        ],
                    )?;
                    Ok(())
                })
                .map_err(|e| CapabilityError::Denied(format!("{}: {e}", id.0)))
        })
        .await
        .map_err(CapabilityError::Denied)?
    }

    /// Registers the abort switch of a host call with abort id `id` (none: it cannot be
    /// aborted). An id aborted before it registered starts aborted.
    pub(crate) fn watch_abort(self: &Arc<Self>, id: Option<&str>) -> AbortWatch {
        let id = id.filter(|i| !i.is_empty() && i.len() <= MAX_ABORT_ID);
        let Some(id) = id else {
            return AbortWatch {
                broker: self.clone(),
                id: None,
                rx: None,
            };
        };
        let mut aborts = self.lock_aborts();
        let early = match aborts.early.iter().position(|e| e == id) {
            Some(i) => {
                aborts.early.remove(i);
                true
            }
            None => false,
        };
        let (tx, rx) = watch::channel(early);
        aborts.by_id.insert(id.to_owned(), tx);
        AbortWatch {
            broker: self.clone(),
            id: Some(id.to_owned()),
            rx: Some(rx),
        }
    }

    /// The abort switch of a host call that its caller aborts by turning `rx` `true` (egress's
    /// `fetch_abort` of the fetch's `requestId`), for [`Broker::ask_watching`].
    /// `None`: it cannot be aborted.
    pub(crate) fn abort_watch(self: &Arc<Self>, rx: Option<watch::Receiver<bool>>) -> AbortWatch {
        AbortWatch {
            broker: self.clone(),
            id: None,
            rx,
        }
    }

    /// Aborts the host call with abort id `id` (`broker_abort`, sent when its JS caller's
    /// signal aborts): a wait on a card ends and the card is cancelled. An id not registered
    /// yet is remembered (at most [`MAX_EARLY_ABORTS`]), so a host call that registers later
    /// starts aborted.
    pub fn abort_host_call(&self, id: &str) {
        if id.is_empty() || id.len() > MAX_ABORT_ID {
            return;
        }
        let mut aborts = self.lock_aborts();
        if let Some(tx) = aborts.by_id.get(id) {
            tx.send_replace(true);
            return;
        }
        if aborts.early.len() == MAX_EARLY_ABORTS {
            aborts.early.pop_front();
        }
        aborts.early.push_back(id.to_owned());
    }

    /// Whether the host call with abort id `id`, registered by [`Broker::watch_abort`], was
    /// aborted: for a long operation to check while it runs.
    pub(crate) fn host_call_aborted(&self, id: &str) -> bool {
        self.lock_aborts()
            .by_id
            .get(id)
            .is_some_and(|tx| *tx.borrow())
    }

    /// Whether the runtime is closing: from just before the harness closes until the next
    /// runtime is built. While it is, an aborted wait keeps its card for the call's rerun.
    pub fn set_closing(&self, closing: bool) {
        self.closing.store(closing, Ordering::SeqCst);
    }

    /// Cancels approval `id` that an aborted host call was waiting on, when it is still
    /// unanswered, no other host call waits on it, and the runtime is not closing: a card no
    /// call waits on must not let an answer run anything.
    fn abandon(&self, id: &ApprovalId) {
        if self.closing.load(Ordering::SeqCst)
            || self
                .lock_waiters()
                .by_key
                .values()
                .any(|w| w.approval == *id)
        {
            return;
        }
        let now = self.clock.now_ms();
        let cancelled = self
            .policy
            .with_tx(|tx| approvals::cancel_waiting(tx, approvals::Cancel::One(id), now));
        match cancelled {
            Ok(n) if n > 0 => self.changed(),
            Ok(_) => {}
            Err(e) => log::error!(target: "pidroid::broker", "cancelling {} failed: {e}", id.0),
        }
    }

    fn lock_aborts(&self) -> std::sync::MutexGuard<'_, Aborts> {
        self.aborts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wakes the host calls waiting on approval `id`: it was just answered (stored).
    pub fn answered(&self, id: &ApprovalId) {
        self.wake(|w| w.approval == *id, Woken::Answered);
    }

    /// Ends every host call waiting on a card ([`Broker::ask`]) with `CapabilityRequired`: the
    /// runtime is closing. Their approvals stay pending, for the calls' reruns.
    pub fn release_waiters(&self) {
        self.end_waiters(|_| true);
    }

    /// Ends the waiters `which` selects ([`Woken::Ended`]).
    fn end_waiters(&self, which: impl Fn(&Waiter) -> bool) {
        self.wake(which, Woken::Ended);
    }

    fn wake(&self, which: impl Fn(&Waiter) -> bool, woken: Woken) {
        let gone: Vec<Waiter> = {
            let mut w = self.lock_waiters();
            let keys: Vec<u64> = w
                .by_key
                .iter()
                .filter(|(_, v)| which(v))
                .map(|(k, _)| *k)
                .collect();
            keys.iter().filter_map(|k| w.by_key.remove(k)).collect()
        };
        if gone.is_empty() {
            return;
        }
        for w in gone {
            let _ = w.wake.send(woken);
        }
        self.waiting_changed();
    }

    /// The tasks with a host call waiting on a card ([`Broker::ask`]), sorted.
    pub fn waiting_tasks(&self) -> Vec<String> {
        self.waiting.borrow().clone()
    }

    /// The [`Broker::waiting_tasks`] as they change.
    pub fn subscribe_waiting(&self) -> watch::Receiver<Vec<String>> {
        self.waiting.subscribe()
    }

    fn waiting_changed(&self) {
        let mut tasks: Vec<String> = self
            .lock_waiters()
            .by_key
            .values()
            .map(|w| w.task.clone())
            .collect();
        tasks.sort();
        tasks.dedup();
        self.waiting.send_if_modified(|cur| {
            let changed = *cur != tasks;
            *cur = tasks;
            changed
        });
    }

    fn lock_waiters(&self) -> std::sync::MutexGuard<'_, Waiters> {
        self.waiters.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// [`Broker::refused`] for a host call of tool call `call` (a refusal for no live call adds
    /// the notice), and the error for it: `CapabilityDenied: <who decided>: <request>`
    /// for a deny (the one place a host call's deny text is made: [`DenyReason::text`], the
    /// JS gate's words), else `CapabilityRequired: <request>`.
    fn refusal(
        &self,
        req: &Request,
        deny: Option<DenyReason>,
        ext: Option<&str>,
        call: Option<&LiveCall>,
    ) -> CapabilityError {
        let at = call.map(LiveCall::attribution).unwrap_or_default();
        self.refused(req, deny.is_some(), ext, call.is_none(), at);
        let what = describe(req);
        match deny {
            Some(reason) => CapabilityError::Denied(format!("{}: {what}", reason.text())),
            None => CapabilityError::Required(what),
        }
    }

    /// The pin stored on the approval of the tool call lease token `call` names for exactly
    /// `req` (a redirect hop of `follow` mode, after a restart): egress connects to that
    /// address, never to a fresh DNS answer (plan 2c F15). `None` when `call` names no live
    /// call or nothing is stored; a stored pin with no valid address is refused
    /// `CapabilityDenied`, and a storage error as [`EgressError::Storage`].
    pub(crate) fn stored_hop_pin(
        &self,
        call: &str,
        req: &Request,
    ) -> Result<Option<HopPin>, EgressError> {
        let Some(task) = self.lease_task(call) else {
            return Ok(None);
        };
        match self
            .policy
            .with_tx(|tx| stored_pin(tx, &task, &req.to_json()))
        {
            Ok(StoredPin::Public) => Ok(None),
            Ok(StoredPin::Pinned(pin)) => Ok(Some(pin)),
            Ok(StoredPin::Unpinned) => Err(EgressError::CapabilityDenied(format!(
                "{}: no pinned address",
                describe(req)
            ))),
            Err(e) => {
                log::error!(target: "pidroid::broker", "stored hop pin lookup failed closed: {e}");
                Err(EgressError::Storage(e.to_string()))
            }
        }
    }

    /// Whether `req` is a pinned redirect hop of task `task_id`, and its pin: the one stored on
    /// this task's approval for exactly `req` (egress's `follow` loop stored it when it asked),
    /// read in `c`.
    fn hop_pin(
        &self,
        c: &Connection,
        task_id: &str,
        req: &Request,
    ) -> Result<StoredPin, PolicyError> {
        if req.path().root() != Root::Net {
            return Ok(StoredPin::Public);
        }
        stored_pin(c, task_id, &req.to_json())
    }

    /// Whether `req` (a later redirect hop of the call `auth` authorized) is covered by the
    /// grant that call used, even if that grant has since expired or ended: a grant of its
    /// verb and path, or a domain-form grant of its registrable domain ([`Grant::applies_to`]),
    /// never for a `pinned` hop (one pinned to a device's address). A deny that applies to
    /// `req` still wins. `call` is the lease token the hop runs under: the hop is attributed to
    /// its thread, so that thread's `conversation` grants count, a deny among them included. A
    /// token that is no longer live covers nothing (the hop then asks, and is refused).
    pub fn covered_by(
        &self,
        auth: &Authorized,
        req: &Request,
        pinned: bool,
        call: Option<&str>,
    ) -> bool {
        let thread = match call {
            None => None,
            Some(token) => match self.lease_call(token) {
                Some(LiveCall { job: Some(job), .. }) => return self.decide_job(&job, req).is_ok(),
                Some(live) => live.thread,
                None => return false,
            },
        };
        let thread = thread.as_deref();
        self.policy
            .with_tx(|tx| {
                let (mode, _) = self.evaluate(tx, req, Leases::None, thread, pinned)?;
                let Some(id) = auth.grant_id else {
                    return Ok(mode == Mode::Allow);
                };
                if mode == Mode::Deny {
                    return Ok(false);
                }
                Ok(grants::grant_by_id(tx, id)?
                    .is_some_and(|g| g.mode == Mode::Allow && g.applies_to(req, pinned, thread)))
            })
            .unwrap_or_else(|e| {
                log::error!(target: "pidroid::broker", "covered_by failed closed: {e}");
                false
            })
    }

    /// Grant `id`, consumed or expired included; `None` when there is none.
    pub fn grant_by_id(&self, id: i64) -> Result<Option<Grant>, PolicyError> {
        self.policy.with_tx(|tx| grants::grant_by_id(tx, id))
    }

    pub fn admin(self: &Arc<Self>) -> GrantAdmin {
        GrantAdmin {
            broker: self.clone(),
        }
    }

    pub fn clock(&self) -> Arc<dyn Clock> {
        self.clock.clone()
    }

    /// The mode for `req` and the grant that decided it, counting the lasting grants (a
    /// `conversation` grant only of `thread`, the thread the request is attributed to) and the
    /// leases `leases` selects, on a path that may cover its target ([`grants::request_grants`]).
    /// `pinned`: `req` is a redirect hop pinned to a device's address; no domain-form grant
    /// ([`path::ResourcePath::is_domain_form`]) applies to it, nor to a request with a pin
    /// stored on the leases' task's approval for it (looked up only when such a grant would
    /// decide). A default `Deny` (anything outside the spec's table) is final: no grant opens
    /// it. A request that does not survive re-validation unchanged is denied (defence in depth:
    /// construction already validates). One for an extension's own permission that lets a
    /// network request run ([`Request::lets_run`]) is denied when that request is. One under
    /// the job root ([`job`]) is denied whatever is granted.
    fn evaluate(
        &self,
        c: &Connection,
        req: &Request,
        leases: Leases<'_>,
        thread: Option<&str>,
        pinned: bool,
    ) -> Result<(Mode, Option<Grant>), PolicyError> {
        // The removal flag is not part of the stored form.
        let revalidated =
            Request::from_json(&req.to_json()).map(
                |r| {
                    if req.removes() {
                        r.removing()
                    } else {
                        r
                    }
                },
            );
        if revalidated.ok().as_ref() != Some(req) {
            log::error!(target: "pidroid::broker", "request not normalized; denied");
            return Ok((Mode::Deny, None));
        }
        if under_job_root(req) {
            return Ok((Mode::Deny, None));
        }
        let default = default_mode(req, &self.defaults);
        if default == Mode::Deny {
            return Ok((Mode::Deny, None));
        }
        if let Some(items) = items_request(req).filter(|i| i.items_op) {
            return self.evaluate_items(c, req, &items, leases, thread, pinned, default);
        }
        if let Some(plain) = req.lets_run() {
            let decided = self.evaluate(c, &plain, leases, thread, pinned)?;
            if decided.0 == Mode::Deny {
                return Ok(decided);
            }
        }
        let decided = |pinned: bool| -> Result<Option<Grant>, PolicyError> {
            let live = grants::request_grants(c, req, self.clock.now_ms(), leases, thread)?;
            Ok(grants::decide(&live, req, pinned, thread).cloned())
        };
        let mut grant = decided(pinned)?;
        // Fail closed: before a domain-form grant allows a request of a task, a pin stored on
        // the task's approval for it counts though the caller gave none.
        if !pinned
            && grant
                .as_ref()
                .is_some_and(|g| g.matching == Match::Prefix && g.path.is_domain_form())
        {
            if let Some(task) = leases.task() {
                if self.hop_pin(c, task, req)? != StoredPin::Public {
                    grant = decided(true)?;
                }
            }
        }
        Ok(match grant {
            Some(g) => (g.mode, Some(g)),
            None => (default, None),
        })
    }

    /// [`Broker::evaluate`] for a request on an items op of a source with choices (design "The
    /// generic picker"; B19, B20): naming items, it is allowed when every item's path is
    /// (`read <itemPath>`), denied when one is; naming none (a directory read), a deny or allow
    /// at the source root decides, else it is allowed when at least one item of the source is
    /// covered. Otherwise an ask grant or `default` decides. A request whose `askArg` is `true`
    /// (P7) asks whatever is covered: only a deny still decides it.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_items(
        &self,
        c: &Connection,
        req: &Request,
        items: &ItemsRequest,
        leases: Leases<'_>,
        thread: Option<&str>,
        pinned: bool,
        default: Mode,
    ) -> Result<(Mode, Option<Grant>), PolicyError> {
        let decided = self.evaluate_covered(c, req, items, leases, thread, pinned, default)?;
        Ok(match decided {
            (Mode::Deny, _) => decided,
            (_, grant) if items.ask_user => (Mode::Ask, grant.filter(|g| g.mode == Mode::Ask)),
            _ => decided,
        })
    }

    /// [`Broker::evaluate_items`] by the grants alone, `askArg` aside.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_covered(
        &self,
        c: &Connection,
        req: &Request,
        items: &ItemsRequest,
        leases: Leases<'_>,
        thread: Option<&str>,
        pinned: bool,
        default: Mode,
    ) -> Result<(Mode, Option<Grant>), PolicyError> {
        let at =
            |target: &path::ResourcePath| self.decide_item(c, req, target, leases, thread, pinned);
        let Some(named) = &items.named else {
            let root = at(req.target())?;
            if root.as_ref().is_some_and(|g| g.mode != Mode::Ask) {
                let g = root.expect("checked");
                return Ok((g.mode, Some(g)));
            }
            let covered = self.covered_below(c, req, items.src, leases, thread, pinned)?;
            if let Some((_, g)) = covered.into_iter().next() {
                return Ok((Mode::Allow, Some(g)));
            }
            return Ok(match root {
                Some(g) => (Mode::Ask, Some(g)),
                None => (default, None),
            });
        };
        let mut decided = Vec::with_capacity(named.len());
        for id in named {
            let Some(p) = item_path(items.src, id) else {
                return Ok((Mode::Deny, None));
            };
            decided.push(at(&p)?);
        }
        if let Some(g) = decided.iter().flatten().find(|g| g.mode == Mode::Deny) {
            return Ok((Mode::Deny, Some(g.clone())));
        }
        if decided
            .iter()
            .all(|g| g.as_ref().is_some_and(|g| g.mode == Mode::Allow))
        {
            return Ok((Mode::Allow, decided.into_iter().next().flatten()));
        }
        Ok(
            match decided.into_iter().flatten().find(|g| g.mode == Mode::Ask) {
                Some(g) => (Mode::Ask, Some(g)),
                None => (default, None),
            },
        )
    }

    /// The grant that decides `req` at `target` (an item path, or the source root), counting
    /// the lasting grants of `thread` and the leases `leases` selects.
    fn decide_item(
        &self,
        c: &Connection,
        req: &Request,
        target: &path::ResourcePath,
        leases: Leases<'_>,
        thread: Option<&str>,
        pinned: bool,
    ) -> Result<Option<Grant>, PolicyError> {
        let live = grants::live_grants(
            c,
            req.verb(),
            &target.candidate_prefixes(),
            self.clock.now_ms(),
            leases,
            thread,
        )?;
        Ok(grants::decide_at(&live, req, target, pinned, thread).cloned())
    }

    /// The items of `src` an allow grant covers for `req` (a grant of an item path itself, live
    /// for `thread` and `leases`), each once with the newest-first grant that covers it, in id
    /// order (ids are decimal: shorter first). A deny at the source root is the caller's to
    /// check.
    fn covered_below(
        &self,
        c: &Connection,
        req: &Request,
        src: &decl::Source,
        leases: Leases<'_>,
        thread: Option<&str>,
        pinned: bool,
    ) -> Result<Vec<(String, Grant)>, PolicyError> {
        let live = grants::live_grants_below(
            c,
            req.verb(),
            req.path(),
            self.clock.now_ms(),
            leases,
            thread,
        )?;
        let mut out: Vec<(String, Grant)> = Vec::new();
        for g in live.into_iter().rev() {
            if g.mode != Mode::Allow || !g.applies_at(req, &g.path, pinned, thread) {
                continue;
            }
            let Some(id) = decl::item_of(src, &g.path) else {
                continue;
            };
            if item_path(src, &id).as_ref() != Some(&g.path) || out.iter().any(|(i, _)| *i == id) {
                continue;
            }
            out.push((id, g));
        }
        out.sort_by(|a, b| (a.0.len(), &a.0).cmp(&(b.0.len(), &b.0)));
        Ok(out)
    }

    /// The items request `req` of the call `call` runs on now (design "Host functions" step 5,
    /// B20): the ids it names that an allow grant covers, in its order, each once; or, naming
    /// none, every covered item of its source. Empty for a request on no source with choices.
    pub(crate) fn covered_items(
        &self,
        req: &Request,
        call: Option<&LiveCall>,
    ) -> Result<Vec<String>, PolicyError> {
        let leases = call.map_or(Leases::None, |c| Leases::Opened(&c.task));
        let thread = call.and_then(|c| c.thread.as_deref());
        self.policy
            .with_tx(|tx| self.covered_in(tx, req, leases, thread))
    }

    /// [`Broker::covered_items`] in `c`, for the leases `leases` selects.
    fn covered_in(
        &self,
        c: &Connection,
        req: &Request,
        leases: Leases<'_>,
        thread: Option<&str>,
    ) -> Result<Vec<String>, PolicyError> {
        let Some(items) = items_request(req) else {
            return Ok(Vec::new());
        };
        let Some(named) = &items.named else {
            let root = self.decide_item(c, req, req.path(), leases, thread, false)?;
            if root.is_some_and(|g| g.mode == Mode::Deny) {
                return Ok(Vec::new());
            }
            let covered = self.covered_below(c, req, items.src, leases, thread, false)?;
            return Ok(covered.into_iter().map(|(id, _)| id).collect());
        };
        let mut out: Vec<String> = Vec::new();
        for id in named {
            if out.contains(id) {
                continue;
            }
            let Some(p) = item_path(items.src, id) else {
                continue;
            };
            let g = self.decide_item(c, req, &p, leases, thread, false)?;
            if g.is_some_and(|g| g.mode == Mode::Allow) {
                out.push(id.clone());
            }
        }
        Ok(out)
    }

    /// The picker card of request `req` on a source with choices, for the call whose leases
    /// `leases` selects, attributed to `thread` (design "The generic picker", "When it
    /// appears"): the source's items from Rust's own call to its choices op ([`ChoiceSource`],
    /// on the caller's blocking thread), those an allow covers listed beside the schema with
    /// their scope (B34), the rest in the schema; the named uncovered items ticked, or with none
    /// named the preselected ones. The choices call is neither rate-counted nor audited
    /// (preflight H19). Fails with the source's typed error: Android's permission off
    /// (`permission_off`, which files its notice once a local day), `unsupported` without a
    /// device or for an empty list (P31), `device_error` for a reply that breaks its contract,
    /// and `none_allowed` with the named items when nothing on the list is left to pick.
    pub(crate) fn picker_for(
        &self,
        req: &Request,
        leases: Leases<'_>,
        thread: Option<&str>,
    ) -> Result<Picker, crate::device::DeviceError> {
        use crate::device::DeviceError;
        let items = items_request(req).ok_or_else(|| DeviceError::Unsupported {
            source: req.path().to_string(),
        })?;
        let src = items.src;
        let choices = src.choices.as_ref().expect("a source with choices");
        let lister = self
            .choices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let unsupported = || DeviceError::Unsupported {
            source: src.path.clone(),
        };
        let listed = lister
            .ok_or_else(unsupported)?
            .list(&src.path)
            .map_err(|text| {
                let e = DeviceError::from_host_error(&text)
                    .unwrap_or_else(|| DeviceError::failed(&text));
                if matches!(e, DeviceError::PermissionOff { .. }) {
                    self.notice_permission_off(src);
                }
                e
            })?;
        if listed.is_empty() {
            return Err(unsupported());
        }
        let decided = self.policy.with_tx(|tx| {
            listed
                .iter()
                .map(|ch| {
                    Ok(match item_path(src, &ch.id) {
                        Some(p) => self
                            .decide_item(tx, req, &p, leases, thread, false)?
                            .filter(|g| g.mode == Mode::Allow),
                        None => None,
                    })
                })
                .collect::<Result<Vec<Option<Grant>>, PolicyError>>()
        });
        let decided = decided.map_err(|e| DeviceError::failed(&e.to_string()))?;
        let mut covered = Vec::new();
        let mut uncovered = Vec::new();
        for (ch, grant) in listed.into_iter().zip(decided) {
            match grant {
                Some(g) => covered.push(Covered {
                    id: ch.id,
                    title: ch.title,
                    scope: covered_scope(g.scope).to_owned(),
                }),
                None => uncovered.push(ch),
            }
        }
        let named = items.named.unwrap_or_default();
        if uncovered.is_empty() {
            return Err(DeviceError::NoneAllowed { items: named });
        }
        // At most `maxPick` start ticked, so a plain Allow of the defaults is never refused
        // (final review I1); the list itself offers every uncovered item.
        let default: Vec<String> = uncovered
            .iter()
            .filter(|ch| {
                if named.is_empty() {
                    ch.preselected
                } else {
                    named.contains(&ch.id)
                }
            })
            .take(choices.max_pick)
            .map(|ch| ch.id.clone())
            .collect();
        Ok(Picker {
            title: choices.title.clone(),
            schema: crate::device::choices::elicitation_schema(
                &choices.title,
                &uncovered,
                &default,
                choices.max_pick,
            ),
            covered,
        })
    }

    /// [`Broker::picker_for`], except that a request whose `askArg` is `true` (P7) gets `None`
    /// when no listed item is left to pick: it runs on the covered items with no card.
    pub(crate) fn picker_or_covered(
        &self,
        req: &Request,
        leases: Leases<'_>,
        thread: Option<&str>,
    ) -> Result<Option<Picker>, crate::device::DeviceError> {
        match self.picker_for(req, leases, thread) {
            Err(crate::device::DeviceError::NoneAllowed { .. })
                if items_request(req).is_some_and(|i| i.ask_user) =>
            {
                Ok(None)
            }
            res => res.map(Some),
        }
    }

    /// Audits a refusal of `req` and, with `notice` and unless it was denied (a deny the user or
    /// the defaults chose needs no prompt), adds its Inbox notice, at most
    /// [`MAX_CAPABILITY_NOTICES`] a day. `notice` is for a refusal that has no tool call to
    /// ask on ([`Broker::authorize`] with no live call); the gate never notices. The audit row
    /// names the conversation and thread `at` the refused call is attributed to.
    /// The notice stores the refused request, which [`Broker::grant_from_notice`] grants. Its
    /// once-per-local-day key is what that grant covers ([`notice_grant_path`]):
    /// `"<verb> <path>"` for `fs` (the grant covers that path), `"<verb> <family root>"`
    /// otherwise, so `net` refusals add one notice per origin, not one per URL.
    fn refused(
        &self,
        req: &Request,
        denied: bool,
        ext: Option<&str>,
        notice: bool,
        at: Attribution,
    ) {
        let (verb, path) = (req.verb().as_str().to_owned(), req.target().to_string());
        let Attribution {
            conversation,
            thread,
        } = at;
        let kind = if denied {
            AuditKind::CapabilityDenied {
                verb,
                path,
                conversation,
                thread,
            }
        } else {
            AuditKind::CapabilityRequired {
                verb,
                path,
                conversation,
                thread,
            }
        };
        self.policy.record(AuditEvent {
            ext: ext.map(str::to_owned),
            kind,
        });
        // A request approved only on its card gets no notice: nothing could grant it from
        // there, and the refused call already says `CapabilityRequired`.
        if !notice || denied || !noticeable(req) {
            return;
        }
        let key = format!("{} {}", req.verb().as_str(), notice_grant_path(req));
        let request: serde_json::Value =
            serde_json::from_str(&req.to_json()).expect("request JSON parses");
        if let Err(e) = self.policy.add_capability_notice(
            &key,
            &local_day(self.clock.as_ref()),
            MAX_CAPABILITY_NOTICES,
            json!({ "request": request }),
        ) {
            log::error!(target: "pidroid::broker", "refusal notice lost: {e}");
        }
    }

    /// P24: Android's runtime permission of device source `src` is off; one
    /// `DevicePermissionOff {source}` notice a local day per source, whose text is the
    /// declaration's `noticeText` ([`crate::ui::inbox`]). No card.
    pub(crate) fn notice_permission_off(&self, src: &crate::device::decl::Source) {
        let day = local_day(self.clock.as_ref());
        if let Err(e) = self.policy.add_notice_once_per_day(
            NoticeKind::DevicePermissionOff,
            &format!("device-permission:{}", src.path),
            &day,
            json!({ "source": src.path }),
        ) {
            log::error!(target: "pidroid::broker", "device permission notice lost: {e}");
        }
    }

    /// Records `event` in the audit log (a host call's own row, e.g. `DeviceRead`).
    pub(crate) fn audit(&self, event: AuditEvent) {
        self.policy.record(event);
    }

    /// From the trusted Inbox: in one transaction, reads undismissed `CapabilityRequired`
    /// notice `notice`, mints an allow grant for `scope` of the request it stored, and
    /// dismisses the notice. The grant is the request's verb on [`notice_grant_path`], matched
    /// by prefix: for `fs`, the refused path and below; for every other root, its family root
    /// (ruling 1c-R13). Refused when the notice is gone, of another kind or stores no valid
    /// request, the request is approved only on its card ([`noticeable`]), or it is denied now
    /// (by default or by a deny grant). A second call for the same notice is refused, so a
    /// double tap mints one grant.
    pub(crate) fn grant_from_notice(
        &self,
        notice: i64,
        scope: GrantScope,
    ) -> Result<NoticeGrant, BrokerError> {
        let now = self.clock.now_ms();
        let out = self.policy.with_tx(|tx| {
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT kind, detail_json FROM notices WHERE id = ?1 AND dismissed = 0",
                    [notice],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((kind, detail)) = row else {
                return Ok(Err(format!("no notice {notice}")));
            };
            if kind != NoticeKind::CapabilityRequired.as_str() {
                return Ok(Err(format!("notice {notice} grants nothing ({kind})")));
            }
            let detail: serde_json::Value = serde_json::from_str(&detail)
                .map_err(|e| PolicyError::Corrupt(format!("bad notice detail: {e}")))?;
            let Some(request) = notice_shows(&detail) else {
                return Ok(Err(format!("notice {notice} names no grantable request")));
            };
            if !noticeable(&request) {
                return Ok(Err(format!(
                    "{} is approved one at a time on its card",
                    request.path()
                )));
            }
            let live = grants::request_grants(tx, &request, now, Leases::None, None)?;
            let denied = default_mode(&request, &self.defaults) == Mode::Deny
                || grants::decide(&live, &request, false, None)
                    .is_some_and(|g| g.mode == Mode::Deny);
            if denied {
                return Ok(Err(format!("{request} is denied")));
            }
            let spec = GrantSpec {
                verb: request.verb(),
                path: notice_grant_path(&request),
                matching: Match::Prefix,
                mode: Mode::Allow,
                scope,
                conversation: None,
                label: None,
            };
            if let Err(e) = validate_spec(&spec) {
                return Ok(Err(e.to_string()));
            }
            let id = grants::insert_grant(tx, &spec, None, now, None)?;
            tx.execute("UPDATE notices SET dismissed = 1 WHERE id = ?1", [notice])?;
            Ok(Ok((id, spec)))
        })?;
        let (id, spec) = match out {
            Ok(granted) => granted,
            Err(why) => return Ok(NoticeGrant::Refused(why)),
        };
        self.policy.notices_changed();
        self.policy.record(AuditEvent {
            ext: None,
            kind: grants::grant_set_audit(&spec),
        });
        Ok(NoticeGrant::Granted(id))
    }
}
/// A redirect hop's pin (egress's `follow` loop, or stored on an approval): the address egress
/// connects to, and whether the hop is a local-network hop (its own card, Once only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HopPin {
    pub ip: IpAddr,
    pub local: bool,
}

/// Whether a request is a pinned redirect hop (stored on an approval).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoredPin {
    /// Not pinned.
    Public,
    /// Pinned.
    Pinned(HopPin),
    /// A pinned hop whose stored address is missing or invalid: refused.
    Unpinned,
}

/// The pin stored on task `task_id`'s approvals for request JSON `rj`: a local-network one
/// first, else the newest with a pinned address.
fn stored_pin(c: &Connection, task_id: &str, rj: &str) -> Result<StoredPin, PolicyError> {
    let stored: Option<(bool, Option<String>)> = c
        .query_row(
            "SELECT local_network, pinned_ip FROM approvals \
             WHERE task_id = ?1 AND request_json = ?2 \
             AND (local_network = 1 OR pinned_ip IS NOT NULL) \
             ORDER BY local_network DESC, attempt DESC LIMIT 1",
            rusqlite::params![task_id, rj],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match stored {
        None => StoredPin::Public,
        Some((local, ip)) => match ip.and_then(|ip| ip.parse::<IpAddr>().ok()) {
            Some(ip) => StoredPin::Pinned(HopPin { ip, local }),
            None => StoredPin::Unpinned,
        },
    })
}

/// Whether `asked`, a request a call's gate let run, stands for the plain request `req` that the
/// call then makes: one for an extension's own permission that lets exactly `req` run
/// ([`Request::lets_run`]).
fn stands_for(asked: &Request, req: &Request) -> bool {
    asked.lets_run().as_ref() == Some(req)
}

/// Whether refusals of `req` add an Inbox notice that can grant it: not for a device source
/// approved one use at a time on its card: a Once-only source (share), a templated one (a link
/// of any scheme, `open`; P19), or one whose items are picked on its card. Nor for an
/// extension's own permission, which only its own card allows.
pub(crate) fn noticeable(req: &Request) -> bool {
    if req.path().root() == Root::Ext {
        return false;
    }
    if req.path().root() != Root::Device {
        return true;
    }
    let family = req.path().family_root();
    let Some(src) = crate::device::decl::sources().get(family.as_str()) else {
        return false;
    };
    src.lasting
        && src.choices.is_none()
        && !src
            .ops
            .values()
            .any(|op| matches!(op.resource, crate::device::decl::Resource::Path(_)))
}

/// What [`Broker::authorize_items`] decided.
#[derive(Debug)]
pub(crate) enum ItemsAuth {
    /// Authorized: run on these items (Rust's ids, which replace the request's).
    Runs(Vec<String>),
    /// Refused by the broker.
    Refused(CapabilityError),
    /// The choices call failed, or no item is left (`none_allowed`).
    Failed(crate::device::DeviceError),
}

/// Whether the newest approval of task `task_id` for exactly `req` is a picker card answered
/// allow.
pub(crate) fn answered_picker(
    c: &Connection,
    task_id: &str,
    req: &Request,
) -> Result<bool, PolicyError> {
    Ok(c.query_row(
        "SELECT answer = 'allow' AND choices IS NOT NULL FROM approvals \
             WHERE task_id = ?1 AND request_json = ?2 ORDER BY attempt DESC LIMIT 1",
        rusqlite::params![task_id, req.to_json()],
        |r| r.get::<_, Option<bool>>(0),
    )
    .optional()?
    .flatten()
    .unwrap_or(false))
}

/// A request on an op of a source with choices whose use is an item (design "The generic
/// picker"): an items op (`items_op`), decided item by item, or a templated one, whose path is
/// below its item (B35).
pub(crate) struct ItemsRequest {
    pub src: &'static decl::Source,
    pub items_op: bool,
    /// The item ids it names: its items argument, or its template's item; `None` when it names
    /// none (B20: the covered items are meant).
    pub named: Option<Vec<String>>,
    /// Its choices' `askArg` is `true` (P7): it asks on the picker unless denied.
    pub ask_user: bool,
}

/// [`ItemsRequest`] of `req`; `None` for any other request.
pub(crate) fn items_request(req: &Request) -> Option<ItemsRequest> {
    if req.path().root() != Root::Device {
        return None;
    }
    let src = decl::sources().get(req.path().as_str())?;
    src.choices.as_ref()?;
    let args = serde_json::Value::Object(req.args().clone());
    let op = src.ops.get(args.get("op")?.as_str()?)?;
    let items_op = match op.resource {
        decl::Resource::Items => true,
        decl::Resource::Path(_) => false,
        decl::Resource::Root => return None,
    };
    let named = decl::named_items(src, op, &args).filter(|n| !n.is_empty());
    let ask_user = decl::asks_user(src, op, &args);
    Some(ItemsRequest {
        src,
        items_op,
        named,
        ask_user,
    })
}

/// The path of item `id` of `src` (its choices' `itemPath`); `None` for a source without
/// choices or an id that makes no valid path.
pub(crate) fn item_path(src: &decl::Source, id: &str) -> Option<path::ResourcePath> {
    let p = path::parse(&src.choices.as_ref()?.item_path.replace("{id}", id)).ok()?;
    (decl::item_of(src, &p).as_deref() == Some(id)).then_some(p)
}

/// How a picker card names the scope of the grant that covers an item (Copy, "Covered item").
fn covered_scope(scope: GrantScope) -> &'static str {
    match scope {
        GrantScope::Always => "Allowed · Always",
        GrantScope::OneHour => "Allowed · 1 hour",
        GrantScope::Conversation => "Allowed · This conversation",
        GrantScope::Once => "Allowed · Once",
    }
}

/// The path a grant from the notice of refused `req` covers, by prefix: an `fs` request's path,
/// the family root of every other ([`path::ResourcePath::family_root`]). A request for what a
/// folder holds grants the folder, as any other write in it does.
pub(crate) fn notice_grant_path(req: &Request) -> path::ResourcePath {
    match req.path().root() {
        Root::Fs => req
            .target()
            .contents_of()
            .and_then(|folder| path::fs(folder).ok())
            .unwrap_or_else(|| req.target().clone()),
        _ => req.target().family_root(),
    }
}

/// The request a `CapabilityRequired` notice's detail stores; `None` for a detail with no valid
/// request.
pub(crate) fn notice_shows(detail: &serde_json::Value) -> Option<Request> {
    Request::from_json(&detail.get("request")?.to_string()).ok()
}

/// `"<verb> <path>"`: the request's verb and target.
fn describe(req: &Request) -> String {
    req.to_string()
}
#[cfg(test)]
mod tests {
    use super::*;

    fn broker() -> (tempfile::TempDir, Arc<Broker>) {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let clock = Arc::new(ManualClock::new(1_795_780_800_000));
        (dir, Broker::new(policy, Defaults::default(), clock))
    }

    fn files_write(path: &str) -> Request {
        Request::fs(path::Verb::Write, path).unwrap()
    }

    fn live(b: &Broker, task: &str) -> String {
        match b.gate(task, None, None, "write", &[], None).unwrap() {
            GateVerdict::Allow { lease } => lease,
            v => panic!("expected Allow, got {v:?}"),
        }
    }

    #[test]
    fn a_notice_for_folder_contents_grants_the_folder() {
        let contents = Request::fs_contents(path::Verb::Write, "/files/photos").unwrap();
        assert_eq!(notice_grant_path(&contents).as_str(), "/fs/files/photos");
    }

    /// Fix round 1 M3: after a wait, a request still not allowed files no second card.
    #[test]
    fn pass_after_wait_files_no_card() {
        let (_dir, b) = broker();
        let lease = live(&b, "t1");
        let res = b.ask_pass(
            &files_write("/files/a"),
            None,
            Some(&lease),
            None,
            false,
            &CardExtras::default(),
        );
        assert!(
            matches!(res, Err(AskPass::Refused(CapabilityError::Required(_)))),
            "{:?}",
            res.err().map(|e| matches!(e, AskPass::Wait(_)))
        );
        assert!(b.pending().unwrap().is_empty());
        assert!(
            b.policy.notices().unwrap().is_empty(),
            "a live call adds no notice"
        );
    }

    async fn ask_aborted(b: &Arc<Broker>, task: &str, abort: &str, path: &str) {
        let lease = live(b, task);
        let mut waiting = b.subscribe_waiting();
        let asker = {
            let (b, abort, req) = (b.clone(), abort.to_owned(), files_write(path));
            tokio::spawn(async move {
                b.ask_until(&req, None, Some(&lease), None, Some(&abort))
                    .await
            })
        };
        let task = task.to_owned();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            waiting.wait_for(|t| t.contains(&task)),
        )
        .await
        .unwrap()
        .unwrap();
        b.abort_host_call(abort);
        match asker.await.unwrap() {
            Err(CapabilityError::Required(m)) => assert_eq!(m, ABORTED_BEFORE_ANSWER),
            other => panic!("expected an aborted wait: {other:?}"),
        }
        assert!(b.waiting_tasks().is_empty());
    }

    /// Fix round 1 M1: an aborted wait cancels its card (an answer can run nothing), unless
    /// the runtime is closing, when the card is kept for the rerun.
    #[tokio::test]
    async fn abort_cancels_card_unless_closing() {
        let (_dir, b) = broker();
        ask_aborted(&b, "t1", "a1", "/files/a").await;
        assert!(b.pending().unwrap().is_empty(), "the card is cancelled");
        b.set_closing(true);
        ask_aborted(&b, "t2", "a2", "/files/b").await;
        assert_eq!(b.pending().unwrap().len(), 1, "kept for the rerun");
    }

    /// An abort that arrives before its host call registers still ends the wait.
    #[tokio::test]
    async fn early_abort_ends_the_wait() {
        let (_dir, b) = broker();
        b.abort_host_call("early");
        let lease = live(&b, "t1");
        let err = b
            .ask_until(
                &files_write("/files/a"),
                None,
                Some(&lease),
                None,
                Some("early"),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, CapabilityError::Required(m) if m == ABORTED_BEFORE_ANSWER));
        assert!(b.pending().unwrap().is_empty());
    }

    fn folder(vfs: &str) -> Request {
        Request::fs_folder(path::Verb::Write, vfs, Some("clone")).unwrap()
    }

    /// The card of a folder request for call `t1`, answered `scope`; the call's lease token.
    fn allow_folder(b: &Arc<Broker>, scope: GrantScope) -> String {
        let reqs = [folder("/files/repo")];
        let GateVerdict::Ask { approval_id } = b
            .gate("t1", Some("c1"), Some("c1"), "git", &reqs, None)
            .unwrap()
        else {
            panic!("expected a card");
        };
        b.answer(&approval_id, ApprovalAnswer::Allow(scope))
            .unwrap();
        match b
            .gate("t1", Some("c1"), Some("c1"), "git", &reqs, None)
            .unwrap()
        {
            GateVerdict::Allow { lease } => lease,
            v => panic!("expected Allow, got {v:?}"),
        }
    }

    /// What a folder answer lets the call do, and what it leaves to other cards.
    fn assert_covers_the_folder_only(b: &Broker, lease: &str) {
        let may = |r: Request| b.authorize(&r, None, Some(lease)).is_ok();
        assert!(may(files_write("/files/repo")));
        assert!(may(files_write("/files/repo/.git/objects/ab/cd")));
        assert!(may(folder("/files/repo/sub")));
        assert!(!may(files_write("/files/repository/a")));
        assert!(!may(files_write("/files/a")));
        assert!(!may(folder("/files")));
        assert!(!may(files_write("/files/repo/a").removing()));
        assert!(!may(
            Request::fs_contents(path::Verb::Write, "/files/repo").unwrap()
        ));
        assert!(!may(Request::fs_contents(
            path::Verb::Write,
            "/files/repo/sub"
        )
        .unwrap()));
    }

    #[test]
    fn a_folder_lease_lasts_as_long_as_its_call() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(1_795_780_800_000));
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let b = Broker::new(policy, Defaults::default(), clock.clone());
        let lease = allow_folder(&b, GrantScope::Once);
        assert_covers_the_folder_only(&b, &lease);

        clock.advance_ms(3 * LEASE_MS);
        assert_covers_the_folder_only(&b, &lease);

        b.cancel_task("t1").unwrap();
        assert!(b
            .authorize(&files_write("/files/repo/a"), None, Some(&lease))
            .is_err());
    }

    #[test]
    fn a_lasting_folder_grant_never_covers_removing() {
        let (_dir, b) = broker();
        let lease = allow_folder(&b, GrantScope::Always);
        assert_covers_the_folder_only(&b, &lease);
        let grants = b.admin().list().unwrap();
        let [g] = grants.as_slice() else {
            panic!("{grants:?}");
        };
        assert_eq!(
            (g.path.as_str(), g.matching),
            ("/fs/files/repo", Match::Files)
        );
        assert_eq!(
            card::grant_sentence(g),
            "Create and change files in /files/repo and below"
        );
    }

    /// An exact grant is one path, so it does not answer for the folder's files.
    #[test]
    fn an_exact_grant_does_not_cover_a_folder_request() {
        let (_dir, b) = broker();
        b.admin()
            .set(GrantSpec {
                verb: path::Verb::Write,
                path: path::fs("/files/repo").unwrap(),
                matching: Match::Exact,
                mode: Mode::Allow,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .unwrap();
        assert_eq!(b.check(&folder("/files/repo"), None), Mode::Ask);
    }

    #[test]
    fn only_a_file_path_takes_a_folder_request() {
        let contents = path::fs_contents("/files/repo").unwrap();
        let file = path::fs("/files/repo").unwrap();
        let args = |v: serde_json::Value| Some(v);
        assert!(Request::new(path::Verb::Write, contents, args(json!({"folder": true}))).is_err());
        for bad in [
            json!({"folder": false}),
            json!({"op": "clone"}),
            json!({"folder": true, "op": "a b\n"}),
            json!({"folder": true, "extra": 1}),
        ] {
            assert!(
                Request::new(path::Verb::Write, file.clone(), args(bad.clone())).is_err(),
                "{bad}"
            );
        }
    }
}
