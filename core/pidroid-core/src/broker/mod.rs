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
mod clock;
mod grants;
pub mod path;
pub mod site;
pub mod wire;

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use tokio::sync::{oneshot, watch};

pub use approvals::{
    Answered, ApprovalAnswer, ApprovalChannel, ApprovalId, DenyReason, GateVerdict,
    PendingApproval, DOMAIN_FOR_HOUR, REQUEST_GRANT, SITE_FOR_HOUR,
};
pub(crate) use approvals::{Deliver, Filed};
use capability::{default_mode, CapabilityRequest, Defaults, Mode, Params};
#[cfg(any(test, feature = "test-hooks"))]
pub use clock::ManualClock;
pub use clock::{local_day, Clock, SystemClock};
pub(crate) use grants::{mode_str, validate_spec};
use grants::{request_from_json, request_json, Leases};
pub use grants::{Grant, GrantAdmin, GrantScope, GrantSpec, Target};

use crate::calendar::CalendarChoice;
use crate::egress::EgressError;
use crate::policy::{AuditEvent, AuditKind, AuditSink, NoticeKind, PolicyError, PolicyStore};

/// A host call's permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authorized {
    /// The grant that allowed it; `None` when a default mode allowed it.
    pub grant_id: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum CapabilityError {
    /// `"<capability> <params>"`: the capability asks, and no grant allows this use.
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
    #[error("approval {0} asks for a lasting grant: allow it for 1h or always, or deny it")]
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
    /// A calendar card's picker (P1): the calendars Rust's own `list` call found. Empty on every
    /// other card.
    pub calendars: Vec<CalendarChoice>,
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
    policy: Arc<PolicyStore>,
    defaults: Defaults,
    clock: Arc<dyn Clock>,
    /// Bumped when an approval is created, answered or cancelled ([`Broker::subscribe`]).
    changes: watch::Sender<u64>,
    /// The live lease tokens ([`GateVerdict::Allow`]), in memory only: a token names its task
    /// until [`Broker::cancel_task`].
    leases: Mutex<LeaseTokens>,
    /// Host calls waiting on a card ([`Broker::ask`]), in memory only.
    waiters: Mutex<Waiters>,
    /// The tasks of [`Broker::waiters`], sorted ([`Broker::waiting_tasks`]).
    waiting: watch::Sender<Vec<String>>,
    /// The abort switches of host calls that may wait ([`Broker::watch_abort`]).
    aborts: Mutex<Aborts>,
    /// The runtime is closing ([`Broker::set_closing`]): an aborted wait keeps its card.
    closing: AtomicBool,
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
    async fn aborted(&mut self) {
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

/// The tool call a lease token names: its task, and the tool it calls (the card's).
#[derive(Debug, Clone)]
pub(crate) struct LiveCall {
    pub task: String,
    pub tool: String,
}

/// Lease token → call, and the reverse index for [`Broker::cancel_task`].
#[derive(Default)]
struct LeaseTokens {
    by_token: HashMap<String, LiveCall>,
    by_task: HashMap<String, String>,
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
            policy,
            defaults,
            clock,
            changes: watch::Sender::new(0),
            leases: Mutex::default(),
            waiters: Mutex::default(),
            waiting: watch::Sender::new(Vec::new()),
            aborts: Mutex::default(),
            closing: AtomicBool::new(false),
        })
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
    /// names, whose live leases count. Consumes nothing; a storage error is `Deny`.
    pub fn check(&self, req: &CapabilityRequest, call: Option<&str>) -> Mode {
        let task = call.and_then(|t| self.lease_task(t));
        let leases = task.as_deref().map_or(Leases::None, Leases::Opened);
        self.policy
            .with_tx(|tx| Ok(self.evaluate(tx, req, leases, false)?.0))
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
    /// to ask on, and gets the refusal back.
    pub fn authorize(
        &self,
        req: &CapabilityRequest,
        ext: Option<&str>,
        call: Option<&str>,
    ) -> Result<Authorized, CapabilityError> {
        let task = call.and_then(|t| self.lease_task(t));
        match self.decide(req, task.as_deref(), None) {
            Ok(auth) => Ok(auth),
            Err(deny) => Err(self.refusal(req, deny, ext, task.is_none())),
        }
    }

    /// The decision on host call `req` of task `task` (its opened leases count), with no side
    /// effect: `Ok` when allowed, else `Err(None)` when it asks, or `Err(Some(reason))` when it
    /// is denied (a deny grant, or the default; a storage error is the default's deny).
    /// `pin`: `req` is a redirect hop pinned to that address (no `Subdomains` grant applies,
    /// [`Broker::evaluate`]). A local-network hop (`local`) is allowed only by the opened
    /// lease that an `Allow(Once)` answer to this task's local-network card for exactly `req`
    /// minted; no other grant or lease counts, and a deny still wins.
    fn decide(
        &self,
        req: &CapabilityRequest,
        task: Option<&str>,
        pin: Option<HopPin>,
    ) -> Result<Authorized, Option<DenyReason>> {
        let now = self.clock.now_ms() as i64;
        let (local, pinned) = (pin.is_some_and(|p| p.local), pin.is_some());
        let decided = self.policy.with_tx(|tx| {
            if !local {
                let leases = task.map_or(Leases::None, Leases::Opened);
                let (mode, grant) = self.evaluate(tx, req, leases, pinned)?;
                return Ok((mode, grant.map(|g| g.id)));
            }
            if let (Mode::Deny, grant) = self.evaluate(tx, req, Leases::None, true)? {
                return Ok((Mode::Deny, grant.map(|g| g.id)));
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
                    rusqlite::params![task, request_json(req), now],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(match lease {
                Some(id) => (Mode::Allow, Some(id)),
                None => (Mode::Ask, None),
            })
        });
        match decided {
            Ok((Mode::Allow, grant_id)) => Ok(Authorized { grant_id }),
            Ok((Mode::Deny, Some(_))) => Err(Some(DenyReason::Grant)),
            Ok((Mode::Deny, None)) => Err(Some(DenyReason::Default)),
            Ok(_) => Err(None),
            Err(e) => {
                log::error!(target: "pidroid::broker", "authorize failed closed: {e}");
                Err(Some(DenyReason::Default))
            }
        }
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
        req: &CapabilityRequest,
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
        req: &CapabilityRequest,
        ext: Option<&str>,
        call: Option<&str>,
        pin: Option<HopPin>,
        abort: Option<&str>,
    ) -> Result<Authorized, CapabilityError> {
        let aborted = self.watch_abort(abort);
        self.ask_watching(req, ext, call, pin, aborted, CardExtras::default())
            .await
    }

    /// [`Broker::ask_until`] for a calendar read (`device:calendar.read`, P1): a card it files
    /// carries the picker, `choices` (the calendars Rust's own `list` call found, the ones the
    /// card shows checked `selected`). Its answer ([`Broker::answer_calendars`], or a plain
    /// allow of the selected ones) mints a [`Target::Calendars`] grant, a lease for `Once`.
    pub async fn ask_calendar(
        self: &Arc<Self>,
        req: &CapabilityRequest,
        ext: Option<&str>,
        call: Option<&str>,
        abort: Option<&str>,
        choices: Vec<CalendarChoice>,
    ) -> Result<Authorized, CapabilityError> {
        let aborted = self.watch_abort(abort);
        let extras = CardExtras { calendars: choices };
        self.ask_watching(req, ext, call, None, aborted, extras)
            .await
    }

    /// [`Broker::ask`] for a host call that `aborted` aborts (egress: the fetch's
    /// `fetch_abort`, [`Broker::abort_watch`]): when it fires while the host call waits, the
    /// wait ends `CapabilityRequired: `[`ABORTED_BEFORE_ANSWER`] and its card is cancelled
    /// ([`Broker::abandon`]: kept while the runtime closes, for the call's rerun). A card it
    /// files carries `extras`.
    pub(crate) async fn ask_watching(
        self: &Arc<Self>,
        req: &CapabilityRequest,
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
                    if !extras.calendars.is_empty() {
                        let b = self.clone();
                        let (req, call) = (req.clone(), call.map(str::to_owned));
                        let picked =
                            blocking(move || b.picked_calendars(&id, &req, call.as_deref()))
                                .await
                                .map_err(CapabilityError::Denied)?;
                        if let Some(auth) = picked {
                            return Ok(auth);
                        }
                    }
                }
            }
        }
    }

    /// After calendar card `id` was answered: the grant its allow minted when the user picked
    /// fewer calendars than the request names (Task 2 review (c)), so the waiting read runs on
    /// the picked ones, the grant's intersection with the request (D2), instead of failing.
    /// `None` when the request is now decided without it (allowed, or denied: a deny still
    /// wins), or the answer minted no live calendar grant sharing a calendar with the request.
    fn picked_calendars(
        &self,
        id: &ApprovalId,
        req: &CapabilityRequest,
        call: Option<&str>,
    ) -> Option<Authorized> {
        let task = call.and_then(|t| self.lease_task(t))?;
        if !matches!(self.decide(req, Some(&task), None), Err(None)) {
            return None;
        }
        let Params::Device { args } = req.params() else {
            return None;
        };
        let requested = crate::calendar::requested_ids(args);
        let now = self.clock.now_ms();
        let found = self.policy.with_tx(|tx| {
            let minted: Vec<i64> = tx
                .prepare("SELECT id FROM grants WHERE approval = ?1 ORDER BY id DESC")?
                .query_map([&id.0], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for gid in minted {
                let Some(g) = grants::grant_by_id(tx, gid)? else {
                    continue;
                };
                let live = g.mode == Mode::Allow
                    && !g.consumed
                    && g.expires_ms.is_none_or(|t| t > now)
                    && g.capability == *req.capability();
                if let (true, Target::Calendars(set)) = (live, &g.target) {
                    if !crate::calendar::effective_ids(set, requested.as_deref()).is_empty() {
                        return Ok(Some(gid));
                    }
                }
            }
            Ok(None)
        });
        match found {
            Ok(grant) => grant.map(|id| Authorized { grant_id: Some(id) }),
            Err(e) => {
                log::error!(target: "pidroid::broker", "reading a calendar answer failed: {e}");
                None
            }
        }
    }

    /// P18, R13: Android's calendar permission is off; one `CalendarAccessOff` notice a local
    /// day.
    pub(crate) fn notice_calendar_off(&self) {
        let day = local_day(self.clock.as_ref());
        if let Err(e) = self.policy.add_notice_once_per_day(
            NoticeKind::CalendarAccessOff,
            "calendar",
            &day,
            json!({}),
        ) {
            log::error!(target: "pidroid::broker", "calendar notice lost: {e}");
        }
    }

    /// Records `event` in the audit log (a host call's own row, e.g. `CalendarRead`).
    pub(crate) fn audit(&self, event: AuditEvent) {
        self.policy.record(event);
    }

    /// One pass of [`Broker::ask`], with no wait: authorized, refused, or the approval to wait
    /// on (filed now, or already pending). For the VFS, which checks inside blocking work.
    /// `may_file`: false after a wait in the same host call, when a request still not allowed
    /// is refused `CapabilityRequired` (no notice) instead of filing a card nothing waits on.
    /// A card it files carries `extras`.
    pub(crate) fn ask_pass(
        &self,
        req: &CapabilityRequest,
        ext: Option<&str>,
        call: Option<&str>,
        pin: Option<HopPin>,
        may_file: bool,
        extras: &CardExtras,
    ) -> Result<Authorized, AskPass> {
        let live = call.and_then(|t| self.lease_call(t));
        let refused = |deny: Option<DenyReason>, notice: bool| {
            AskPass::Refused(self.refusal(req, deny, ext, notice))
        };
        let task = live.as_ref().map(|c| c.task.as_str());
        match self.decide(req, task, pin) {
            Ok(auth) => return Ok(auth),
            Err(Some(reason)) => return Err(refused(Some(reason), task.is_none())),
            Err(None) => {}
        }
        let Some(live) = live else {
            return Err(refused(None, true));
        };
        if !may_file {
            // Decided once more after a wait: a deny answer to the card is `CapabilityDenied`.
            let denied = self
                .policy
                .with_tx(|tx| self.denied_now(tx, &live.task, req, pin))
                .unwrap_or(Some(DenyReason::Default));
            return Err(refused(denied, false));
        }
        let task = Some(live.task.as_str());
        let filed = self
            .policy
            .with_tx(|tx| self.file_approval(tx, &live.task, &live.tool, req, pin, None, extras));
        match filed {
            Ok(Filed::Runs) => self
                .decide(req, task, pin)
                .map_err(|deny| refused(deny, false)),
            Ok(Filed::Denied(reason)) => Err(refused(Some(reason), false)),
            Ok(Filed::Full) => Err(refused(None, false)),
            Ok(Filed::Pending { id, created }) => {
                if created {
                    self.filed(vec![(id.clone(), req.capability().to_string())], ext);
                }
                Err(AskPass::Wait(id))
            }
            Err(e) => {
                log::error!(target: "pidroid::broker", "filing an approval failed closed: {e}");
                Err(refused(Some(DenyReason::Default), false))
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
                        "UPDATE grants SET expires_ms = ?2 WHERE approval = ?1 AND scope = 'once' \
                     AND expires_ms IS NULL AND consumed = 0",
                        rusqlite::params![id.0, (now + LEASE_MS) as i64],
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
        let now = self.clock.now_ms() as i64;
        let cancelled = self.policy.with_tx(|tx| {
            Ok(tx.execute(
                "UPDATE approvals SET answer = 'cancelled', answered_ms = ?2, delivered = 1 \
                 WHERE id = ?1 AND answer IS NULL",
                rusqlite::params![id.0, now],
            )?)
        });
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

    /// [`Broker::refused`], and the error for it: `CapabilityDenied: <who decided>: <request>`
    /// for a deny (the one place a host call's deny text is made: [`DenyReason::text`], the
    /// JS gate's words), else `CapabilityRequired: <request>`.
    fn refusal(
        &self,
        req: &CapabilityRequest,
        deny: Option<DenyReason>,
        ext: Option<&str>,
        notice: bool,
    ) -> CapabilityError {
        self.refused(req, deny.is_some(), ext, notice);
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
        req: &CapabilityRequest,
    ) -> Result<Option<HopPin>, EgressError> {
        let Some(task) = self.lease_task(call) else {
            return Ok(None);
        };
        match self
            .policy
            .with_tx(|tx| stored_pin(tx, &task, &request_json(req)))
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
        req: &CapabilityRequest,
    ) -> Result<StoredPin, PolicyError> {
        if !matches!(req.params(), Params::Net { .. }) {
            return Ok(StoredPin::Public);
        }
        stored_pin(c, task_id, &request_json(req))
    }

    /// Whether `req` (a later redirect hop of the call `auth` authorized) is covered by the
    /// grant that call used, even if that grant has since expired or ended: a grant of its
    /// capability, or a `Subdomains` grant of its registrable domain ([`Grant::applies_to`]),
    /// never for a `pinned` hop (one pinned to a device's address). A deny that applies to
    /// `req` still wins.
    pub fn covered_by(&self, auth: &Authorized, req: &CapabilityRequest, pinned: bool) -> bool {
        self.policy
            .with_tx(|tx| {
                let (mode, _) = self.evaluate(tx, req, Leases::None, pinned)?;
                let Some(id) = auth.grant_id else {
                    return Ok(mode == Mode::Allow);
                };
                if mode == Mode::Deny {
                    return Ok(false);
                }
                Ok(grants::grant_by_id(tx, id)?
                    .is_some_and(|g| g.mode == Mode::Allow && g.applies_to(req, pinned)))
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

    /// The mode for `req` and the grant that decided it, counting the lasting grants and the
    /// leases `leases` selects, of its capability and of its registrable domain's
    /// ([`grants::request_grants`]). `pinned`: `req` is a redirect hop pinned to a device's
    /// address; no [`Target::Subdomains`] grant applies to it, nor to a request with a pin
    /// stored on the leases' task's approval for it (looked up only when such a grant would
    /// decide). A default `Deny` (anything outside the spec's table) is final: no grant opens
    /// it. A request that does not survive re-validation unchanged is denied (defence in depth:
    /// construction already validates).
    fn evaluate(
        &self,
        c: &Connection,
        req: &CapabilityRequest,
        leases: Leases<'_>,
        pinned: bool,
    ) -> Result<(Mode, Option<Grant>), PolicyError> {
        let revalidated = CapabilityRequest::new(req.capability().clone(), req.params().clone());
        if revalidated.ok().as_ref() != Some(req) {
            log::error!(target: "pidroid::broker", "request not normalized; denied");
            return Ok((Mode::Deny, None));
        }
        let default = default_mode(req.capability(), &self.defaults);
        if default == Mode::Deny {
            return Ok((Mode::Deny, None));
        }
        let decided = |pinned: bool| -> Result<Option<Grant>, PolicyError> {
            let live = grants::request_grants(c, req, self.clock.now_ms(), leases, pinned)?;
            Ok(grants::decide(&live, req, pinned).cloned())
        };
        let mut grant = decided(pinned)?;
        // Fail closed: before a `Subdomains` grant allows a request of a task, a pin stored on
        // the task's approval for it counts though the caller gave none.
        if !pinned
            && grant
                .as_ref()
                .is_some_and(|g| g.target == Target::Subdomains)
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

    /// Audits a refusal of `req` and, with `notice` and unless it was denied (a deny the user or
    /// the defaults chose needs no prompt), adds its Inbox notice, at most
    /// [`MAX_CAPABILITY_NOTICES`] a day. `notice` is for a refusal that has no tool call to
    /// ask on ([`Broker::authorize`] with no live call); the gate never notices.
    /// The notice stores the refused request, which [`Broker::grant_from_notice`] grants. Its
    /// once-per-local-day key is what that grant covers: `"<capability> <path>"` for `fs`
    /// (the grant covers that path), the capability alone otherwise (the grant covers every
    /// use; `net:<origin>` is already origin-wide), so `net` refusals add one notice per
    /// origin, not one per URL.
    fn refused(&self, req: &CapabilityRequest, denied: bool, ext: Option<&str>, notice: bool) {
        let capability = req.capability().to_string();
        let kind = if denied {
            AuditKind::CapabilityDenied {
                capability: capability.clone(),
            }
        } else {
            AuditKind::CapabilityRequired {
                capability: capability.clone(),
            }
        };
        self.policy.record(AuditEvent {
            ext: ext.map(str::to_owned),
            kind,
        });
        // A capability approved only on its card, or only for calendars chosen on its card,
        // gets no notice: nothing could grant it from there, and the refused call already says
        // `CapabilityRequired`.
        if !notice || denied || card_only(&capability) || calendar_scoped(&capability) {
            return;
        }
        let key = match req.params() {
            Params::Fs { .. } => describe(req),
            _ => capability.clone(),
        };
        let request: serde_json::Value =
            serde_json::from_str(&request_json(req)).expect("request JSON parses");
        if let Err(e) = self.policy.add_capability_notice(
            &key,
            &local_day(self.clock.as_ref()),
            MAX_CAPABILITY_NOTICES,
            json!({ "capability": capability, "request": request }),
        ) {
            log::error!(target: "pidroid::broker", "refusal notice lost: {e}");
        }
    }

    /// From the trusted Inbox: in one transaction, reads undismissed `CapabilityRequired`
    /// notice `notice`, mints an allow grant for `scope` of the request it stored, and
    /// dismisses the notice. The grant covers what the notice card names
    /// ([`notice_shows`]): for `fs`, the refused path and below (`Target::FsPrefix`); for
    /// every other capability, every use (`Target::Any`, ruling 1c-R13). Refused when the
    /// notice is gone, of another kind or stores no valid request, or the capability is denied
    /// now (by default or by a deny grant). A second call for the same notice is refused, so a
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
            // A notice from before the request was stored has none: refused (no migration).
            let request = detail
                .get("request")
                .and_then(|r| request_from_json(&r.to_string()).ok())
                .filter(|r| {
                    detail["capability"].as_str() == Some(r.capability().to_string().as_str())
                });
            let Some(request) = request else {
                return Ok(Err(format!("notice {notice} names no grantable request")));
            };
            let target = notice_target(&request);
            let capability = request.into_parts().0;
            if card_only(&capability.to_string()) {
                return Ok(Err(format!(
                    "{capability} is approved one at a time on its card"
                )));
            }
            let denied = default_mode(&capability, &self.defaults) == Mode::Deny
                || grants::live_grants(tx, &capability, now, Leases::None)?
                    .iter()
                    .any(|g| g.mode == Mode::Deny);
            if denied {
                return Ok(Err(format!("{capability} is denied")));
            }
            let spec = GrantSpec {
                capability,
                target,
                mode: Mode::Allow,
                scope,
            };
            if let Err(e) = validate_spec(&spec) {
                return Ok(Err(e.to_string()));
            }
            let id = grants::insert_grant(tx, &spec, now, None)?;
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
            kind: AuditKind::GrantSet {
                capability: spec.capability.to_string(),
                mode: grants::mode_str(spec.mode).into(),
                scope: spec.scope.as_str().into(),
            },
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

/// Whether `capability` is approved one use at a time on its approval card, never granted from
/// an Inbox notice (whose grant would cover every use, `Target::Any`): `device:intents.open`
/// (a link of any scheme; G2) and `device:share`. Their refusals add no notice.
pub(crate) fn card_only(capability: &str) -> bool {
    matches!(capability, "device:intents.open" | "device:share")
}

/// Whether `capability` is allowed only for the calendars chosen on its card's picker
/// (`device:calendar.read`, P4): never capability-wide ([`grants::validate_spec`]), never from
/// an Inbox notice (its refusals add none), and never from a pickerless card ([`Broker::gate`]
/// denies what would file one).
pub(crate) fn calendar_scoped(capability: &str) -> bool {
    capability == "device:calendar.read"
}

/// What a grant from the notice of refused `req` covers: an `fs` request's path and below,
/// any use of every other capability.
fn notice_target(req: &CapabilityRequest) -> Target {
    match req.params() {
        Params::Fs { path } => Target::FsPrefix(path.clone()),
        _ => Target::Any,
    }
}

/// What a `CapabilityRequired` notice's grant would cover, for its card: the capability and,
/// for `fs`, the text of the [`Target::FsPrefix`] the grant gets ([`prefix_text`], as the
/// grants screen shows it). `None` for a detail with no valid request.
pub(crate) fn notice_shows(detail: &serde_json::Value) -> Option<(String, Option<String>)> {
    let req = request_from_json(&detail.get("request")?.to_string()).ok()?;
    let covers = match req.params() {
        Params::Fs { path } => Some(prefix_text(path)),
        _ => None,
    };
    Some((req.capability().to_string(), covers))
}

/// What a [`Target::FsPrefix`] of `path` covers, as text: `all of <path>` for a mount or a
/// `/shared` tree root, else `<path> and below`.
pub(crate) fn prefix_text(path: &str) -> String {
    let segs = path.split('/').filter(|s| !s.is_empty()).count();
    let root = segs <= 1 || (path.starts_with("/shared/") && segs == 2);
    if root {
        format!("all of {path}")
    } else {
        format!("{path} and below")
    }
}

/// `"<capability> <params>"`, or the capability alone when there are no parameters.
fn describe(req: &CapabilityRequest) -> String {
    let cap = req.capability().to_string();
    match req.params() {
        Params::None => cap,
        Params::Fs { path } => format!("{cap} {path}"),
        Params::Net { method, url } => format!("{cap} {method} {url}"),
        Params::Device { args } => format!("{cap} {args}"),
        // The arguments are the caller's own and may be long: the tool names the call.
        Params::Mcp { .. } => cap,
    }
}

#[cfg(test)]
mod tests {
    use super::capability::Capability;
    use super::*;

    fn broker() -> (tempfile::TempDir, Arc<Broker>) {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let clock = Arc::new(ManualClock::new(1_795_780_800_000));
        (dir, Broker::new(policy, Defaults::default(), clock))
    }

    fn files_write(path: &str) -> CapabilityRequest {
        CapabilityRequest::new(
            Capability::Fs {
                mount: capability::Mount::Files,
                op: capability::FsOp::Write,
            },
            Params::Fs { path: path.into() },
        )
        .unwrap()
    }

    fn live(b: &Broker, task: &str) -> String {
        match b.gate(task, "write", &[], None).unwrap() {
            GateVerdict::Allow { lease } => lease,
            v => panic!("expected Allow, got {v:?}"),
        }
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
}
