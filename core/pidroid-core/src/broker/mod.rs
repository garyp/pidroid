//! The capability broker (spec §7.3): grants, checks and approvals.
//!
//! Rust is the only security boundary. [`Broker::authorize`] matches every host call against
//! the grants stored in `policy.db`; [`Broker::gate`] is flow control for the runtime's
//! `beforeTool` hook and never authorizes a host call by itself.

mod approvals;
pub mod capability;
mod clock;
mod grants;
pub mod wire;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use tokio::sync::watch;

pub(crate) use approvals::Deliver;
pub use approvals::{
    Answered, ApprovalAnswer, ApprovalChannel, ApprovalId, DenyReason, GateVerdict,
    PendingApproval, REQUEST_GRANT,
};
use capability::{
    default_mode, parse_capability, CapabilityRequest, Defaults, Mode, Params, ParsedCapability,
};
#[cfg(feature = "test-hooks")]
pub use clock::ManualClock;
pub use clock::{local_day, Clock, SystemClock};
use grants::Leases;
pub(crate) use grants::{mode_str, validate_spec};
pub use grants::{Grant, GrantAdmin, GrantScope, GrantSpec, Target};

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

/// Most `CapabilityRequired` notices a local day; one `CapabilityOverflow` notice stands for
/// the rest.
pub const MAX_CAPABILITY_NOTICES: usize = 50;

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
}

/// Lease token → task, and the reverse index for [`Broker::cancel_task`].
#[derive(Default)]
struct LeaseTokens {
    by_token: HashMap<String, String>,
    by_task: HashMap<String, String>,
}

impl Broker {
    pub fn new(policy: Arc<PolicyStore>, defaults: Defaults, clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self {
            policy,
            defaults,
            clock,
            changes: watch::Sender::new(0),
            leases: Mutex::default(),
        })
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
            .with_tx(|tx| Ok(self.evaluate(tx, req, leases)?.0))
            .unwrap_or_else(|e| {
                log::error!(target: "pidroid::broker", "check failed closed: {e}");
                Mode::Deny
            })
    }

    /// Authorizes one host call of the tool call lease token `call` names (`None` when it
    /// names none). `call` is the token [`Broker::gate`] returned with `Allow`, never a task
    /// id: an unknown or ended token names no call, so code that only knows a task id gets no
    /// lease. Consumes nothing: a lease of the call covers each of its matching host calls
    /// while it is live (ruling O9). A refusal is audited and adds a `CapabilityRequired`
    /// notice (one per capability per local day).
    pub fn authorize(
        &self,
        req: &CapabilityRequest,
        ext: Option<&str>,
        call: Option<&str>,
    ) -> Result<Authorized, CapabilityError> {
        let task = call.and_then(|t| self.lease_task(t));
        let leases = task.as_deref().map_or(Leases::None, Leases::Opened);
        let decided = self.policy.with_tx(|tx| {
            let (mode, grant) = self.evaluate(tx, req, leases)?;
            Ok((mode, grant.map(|g| g.id)))
        });
        let mode = match decided {
            Ok((Mode::Allow, grant_id)) => return Ok(Authorized { grant_id }),
            Ok((mode, _)) => mode,
            Err(e) => {
                log::error!(target: "pidroid::broker", "authorize failed closed: {e}");
                Mode::Deny
            }
        };
        let denied = mode == Mode::Deny;
        self.refused(&req.capability().to_string(), denied, ext);
        let what = describe(req);
        Err(if denied {
            CapabilityError::Denied(what)
        } else {
            CapabilityError::Required(what)
        })
    }

    /// Whether `req` (a later redirect hop of the call `auth` authorized) is covered by the
    /// grant that call used, even if that grant has since expired or ended. A deny that
    /// applies to `req` still wins.
    pub fn covered_by(&self, auth: &Authorized, req: &CapabilityRequest) -> bool {
        let Some(id) = auth.grant_id else {
            return self.check(req, None) == Mode::Allow;
        };
        self.policy
            .with_tx(|tx| {
                if self.evaluate(tx, req, Leases::None)?.0 == Mode::Deny {
                    return Ok(false);
                }
                Ok(grants::grant_by_id(tx, id)?.is_some_and(|g| {
                    g.mode == Mode::Allow
                        && g.capability == *req.capability()
                        && g.target.covers(req.params())
                }))
            })
            .unwrap_or_else(|e| {
                log::error!(target: "pidroid::broker", "covered_by failed closed: {e}");
                false
            })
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
    /// leases `leases` selects. A default `Deny` (anything outside the spec's table) is final:
    /// no grant opens it. A request that does not survive re-validation unchanged is denied
    /// (defence in depth: construction already validates).
    fn evaluate(
        &self,
        c: &Connection,
        req: &CapabilityRequest,
        leases: Leases<'_>,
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
        let live = grants::live_grants(c, req.capability(), self.clock.now_ms(), leases)?;
        Ok(match grants::decide(&live, req) {
            Some(g) => (g.mode, Some(g.clone())),
            None => (default, None),
        })
    }

    /// Audits a refusal of `capability` and, unless it was denied (a deny the user or the
    /// defaults chose needs no prompt), adds its once-per-local-day Inbox notice, at most
    /// [`MAX_CAPABILITY_NOTICES`] a day.
    fn refused(&self, capability: &str, denied: bool, ext: Option<&str>) {
        let capability = capability.to_owned();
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
        // A capability approved only on its card gets no notice: nothing could grant it from
        // there, and the refused call already says `CapabilityRequired`.
        if denied || card_only(&capability) {
            return;
        }
        if let Err(e) = self.policy.add_capability_notice(
            &capability,
            &local_day(self.clock.as_ref()),
            MAX_CAPABILITY_NOTICES,
            json!({ "capability": capability }),
        ) {
            log::error!(target: "pidroid::broker", "refusal notice lost: {e}");
        }
    }

    /// From the trusted Inbox: in one transaction, reads undismissed `CapabilityRequired`
    /// notice `notice`, mints an allow grant of its stored capability over every use
    /// (`Target::Any`, ruling 1c-R13) for `scope`, and dismisses the notice. Refused when the
    /// notice is gone or of another kind, or the capability is denied now (by default or by a
    /// deny grant). A second call for the same notice is refused, so a double tap mints one
    /// grant.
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
            let capability = match detail["capability"].as_str().map(parse_capability) {
                Some(Ok(ParsedCapability::Capability(c))) => c,
                _ => {
                    return Ok(Err(format!(
                        "notice {notice} names no grantable capability"
                    )))
                }
            };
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
                target: Target::Any,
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

/// Whether `capability` is approved one use at a time on its approval card, never granted from
/// an Inbox notice (whose grant would cover every use, `Target::Any`): `device:intents.open`
/// (a link of any scheme; G2) and `device:share`. Their refusals add no notice.
pub(crate) fn card_only(capability: &str) -> bool {
    matches!(capability, "device:intents.open" | "device:share")
}

/// `"<capability> <params>"`, or the capability alone when there are no parameters.
fn describe(req: &CapabilityRequest) -> String {
    let cap = req.capability().to_string();
    match req.params() {
        Params::None => cap,
        Params::Fs { path } => format!("{cap} {path}"),
        Params::Net { method, url } => format!("{cap} {method} {url}"),
        Params::Device { args } => format!("{cap} {args}"),
    }
}
