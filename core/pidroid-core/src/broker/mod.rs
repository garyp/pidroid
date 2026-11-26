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

use std::sync::Arc;

use rusqlite::Connection;
use serde_json::json;

pub(crate) use approvals::Deliver;
pub use approvals::{
    Answered, ApprovalAnswer, ApprovalChannel, ApprovalId, DenyReason, GateVerdict, PendingApproval,
};
use capability::{default_mode, Capability, CapabilityRequest, Defaults, Mode, Params};
#[cfg(feature = "test-hooks")]
pub use clock::ManualClock;
pub use clock::{local_day, Clock, SystemClock};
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
    #[error("approval {0} not answered yet")]
    Unanswered(String),
    #[error("invalid grant: {0}")]
    InvalidGrant(String),
    #[error(transparent)]
    Policy(#[from] PolicyError),
}

pub struct Broker {
    policy: Arc<PolicyStore>,
    defaults: Defaults,
    clock: Arc<dyn Clock>,
}

impl Broker {
    pub fn new(policy: Arc<PolicyStore>, defaults: Defaults, clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self {
            policy,
            defaults,
            clock,
        })
    }

    /// The mode that applies to `req` now. Consumes nothing; a storage error is `Deny`.
    pub fn check(&self, req: &CapabilityRequest) -> Mode {
        self.policy
            .with_tx(|tx| Ok(self.evaluate(tx, req)?.0))
            .unwrap_or_else(|e| {
                log::error!(target: "pidroid::broker", "check failed closed: {e}");
                Mode::Deny
            })
    }

    /// Authorizes one host call. A `Once` grant that allows it is consumed atomically, so it
    /// authorizes exactly one call. A refusal is audited and adds a `CapabilityRequired`
    /// notice (one per capability per local day).
    pub fn authorize(
        &self,
        req: &CapabilityRequest,
        ext: Option<&str>,
    ) -> Result<Authorized, CapabilityError> {
        let decided = self.policy.with_tx(|tx| {
            let (mode, grant) = self.evaluate(tx, req)?;
            let Some(g) = grant.filter(|_| mode == Mode::Allow) else {
                return Ok((mode, None));
            };
            if g.scope == GrantScope::Once {
                let changed = tx.execute(
                    "UPDATE grants SET consumed = 1 WHERE id = ?1 AND consumed = 0",
                    [g.id],
                )?;
                if changed != 1 {
                    return Ok((Mode::Ask, None));
                }
            }
            Ok((Mode::Allow, Some(g.id)))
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
    /// grant that call used, even if that grant has since been consumed or expired. A deny
    /// that applies to `req` still wins.
    pub fn covered_by(&self, auth: &Authorized, req: &CapabilityRequest) -> bool {
        let Some(id) = auth.grant_id else {
            return self.check(req) == Mode::Allow;
        };
        self.policy
            .with_tx(|tx| {
                if self.evaluate(tx, req)?.0 == Mode::Deny {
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

    /// The most restrictive mode among the live deny and ask grants of `capability` (an `fs`
    /// capability) whose path lies strictly below directory `dir`: `Deny` over `Ask`, `None`
    /// when there is neither. A call that moves or removes `dir` as a whole would otherwise
    /// reach those paths without matching their grants. A storage error is `Deny`.
    pub fn has_restrictive_grant_below(&self, capability: &Capability, dir: &str) -> Option<Mode> {
        let dir = dir.trim_end_matches('/');
        let below = |p: &str| {
            p.strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/') && rest.len() > 1)
        };
        let live = self
            .policy
            .with_tx(|tx| grants::live_grants(tx, capability, self.clock.now_ms()));
        let live = match live {
            Ok(live) => live,
            Err(e) => {
                log::error!(target: "pidroid::broker", "grant query failed closed: {e}");
                return Some(Mode::Deny);
            }
        };
        live.iter()
            .filter(|g| match &g.target {
                Target::FsPrefix(p) => below(p.trim_end_matches('/')),
                Target::Exact(Params::Fs { path }) => below(path),
                _ => false,
            })
            .map(|g| g.mode)
            .filter(|m| *m != Mode::Allow)
            .min_by_key(|m| match m {
                Mode::Deny => 0,
                _ => 1,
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

    /// The mode for `req` and the grant that decided it. A default `Deny` (anything outside
    /// the spec's table) is final: no grant opens it. A request that does not survive
    /// re-validation unchanged is denied (defence in depth: construction already validates).
    fn evaluate(
        &self,
        c: &Connection,
        req: &CapabilityRequest,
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
        let live = grants::live_grants(c, req.capability(), self.clock.now_ms())?;
        Ok(match grants::decide(&live, req) {
            Some(g) => (g.mode, Some(g.clone())),
            None => (default, None),
        })
    }

    /// Audits a refusal of `capability` and adds its once-per-local-day Inbox notice.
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
        if let Err(e) = self.policy.add_notice_once_per_day(
            NoticeKind::CapabilityRequired,
            &capability,
            &local_day(self.clock.as_ref()),
            json!({ "capability": capability }),
        ) {
            log::error!(target: "pidroid::broker", "refusal notice lost: {e}");
        }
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
    }
}
