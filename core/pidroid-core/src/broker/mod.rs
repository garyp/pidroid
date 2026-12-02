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
use std::net::IpAddr;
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
    default_mode, CapabilityRequest, Defaults, Mode, Params,
};
#[cfg(feature = "test-hooks")]
pub use clock::ManualClock;
pub use clock::{local_day, Clock, SystemClock};
use grants::{request_from_json, request_json, Leases};
pub(crate) use grants::{mode_str, validate_spec};
pub use grants::{Grant, GrantAdmin, GrantScope, GrantSpec, Target};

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
    /// Task → redirect hop URL → the private address it was pinned to
    /// ([`Broker::pin_hop`]), until [`Broker::cancel_task`].
    local_hops: HashMap<String, HashMap<String, HopAddr>>,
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
        Err(self.refusal(req, mode == Mode::Deny, ext, task.is_none()))
    }

    /// [`Broker::refused`], and the error for it.
    fn refusal(
        &self,
        req: &CapabilityRequest,
        denied: bool,
        ext: Option<&str>,
        notice: bool,
    ) -> CapabilityError {
        self.refused(req, denied, ext, notice);
        let what = describe(req);
        if denied {
            CapabilityError::Denied(what)
        } else {
            CapabilityError::Required(what)
        }
    }

    /// Pins redirect hop `url` (a `Location` egress returned to tool call `call`, in `manual`
    /// mode) to `ip`, the private address egress connects to for it.
    /// - `local` (a hop from another origin into a private address): from then on, in that
    ///   call, [`Broker::gate`] asks for `url` on a local-network card that no grant, site grant
    ///   or other lease covers, and egress connects to exactly `ip` once that card is allowed
    ///   ([`Broker::authorize_local_hop`]).
    /// - not `local` (a same-origin redirect inside a pinned device): the hop follows the
    ///   normal page and site rules, and egress connects to `ip`, the earlier hop's address.
    ///
    /// A URL already pinned keeps its first address (a non-local pin becomes local, never the
    /// reverse). Returns `false` (nothing pinned) when `call` names no live task. The key is
    /// the exact URL, so any later fetch of that URL in the call (not only the hop's) is the
    /// pinned hop. The gate stores the pin on the hop's approval row, so it outlives a restart
    /// ([`Broker::hop_address`]).
    pub(crate) fn pin_hop(&self, call: &str, url: &str, ip: IpAddr, local: bool) -> bool {
        let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        let Some(task) = tokens.by_token.get(call).cloned() else {
            return false;
        };
        let pin = tokens
            .local_hops
            .entry(task)
            .or_default()
            .entry(url.to_owned())
            .or_insert(HopAddr { ip, local });
        pin.local |= local;
        true
    }

    /// The pin of redirect hop `url` of the tool call lease token `call` names: the in-memory
    /// pin, else (after a restart) the one stored on this call's approval for a GET of `url`,
    /// which is pinned again in memory. A pinned hop with no valid stored address is refused
    /// `CapabilityDenied`; a storage error is refused as [`EgressError::Storage`] (both fail
    /// closed, but only the first is a permission decision).
    pub(crate) fn hop_address(
        &self,
        call: &str,
        url: &str,
    ) -> Result<Option<HopAddr>, EgressError> {
        let task = {
            let tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
            let Some(task) = tokens.by_token.get(call).cloned() else {
                return Ok(None);
            };
            if let Some(pin) = tokens.local_hops.get(&task).and_then(|h| h.get(url)) {
                return Ok(Some(*pin));
            }
            task
        };
        let Some(req) = url::Url::parse(url).ok().and_then(|u| {
            let origin = crate::egress::origin_of(&u)?;
            CapabilityRequest::new(
                capability::Capability::Net { origin },
                Params::Net {
                    method: "GET".into(),
                    url: url.to_owned(),
                },
            )
            .ok()
        }) else {
            return Ok(None);
        };
        let unpinned =
            || EgressError::CapabilityDenied(format!("{}: no pinned address", describe(&req)));
        match self.policy.with_tx(|tx| stored_pin(tx, &task, &request_json(&req))) {
            Ok(HopPin::Public) => Ok(None),
            Ok(HopPin::Pinned(pin)) => {
                let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
                let hops = tokens.local_hops.entry(task).or_default();
                Ok(Some(*hops.entry(url.to_owned()).or_insert(pin)))
            }
            Ok(HopPin::Unpinned) => Err(unpinned()),
            Err(e) => {
                log::error!(target: "pidroid::broker", "local hop lookup failed closed: {e}");
                Err(EgressError::Storage(e.to_string()))
            }
        }
    }

    /// Whether `req` is a pinned redirect hop of task `task_id`, and its pin: the in-memory one
    /// ([`Broker::pin_hop`]), else the one stored on this task's approval for exactly `req` (a
    /// restart), read in `c`.
    fn hop_pin(
        &self,
        c: &Connection,
        task_id: &str,
        req: &CapabilityRequest,
    ) -> Result<HopPin, PolicyError> {
        let Params::Net { url, .. } = req.params() else {
            return Ok(HopPin::Public);
        };
        let memory = {
            let tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
            tokens.local_hops.get(task_id).and_then(|h| h.get(url)).copied()
        };
        match memory {
            Some(pin) => Ok(HopPin::Pinned(pin)),
            None => stored_pin(c, task_id, &request_json(req)),
        }
    }

    /// [`Broker::authorize`] for a local-network redirect hop ([`Broker::pin_hop`]): allowed
    /// only by the opened lease that an `Allow(Once)` answer to this call's local-network card
    /// for exactly `req` minted. No other grant or lease counts; a deny still wins.
    pub(crate) fn authorize_local_hop(
        &self,
        req: &CapabilityRequest,
        ext: Option<&str>,
        call: &str,
    ) -> Result<Authorized, CapabilityError> {
        let task = self.lease_task(call);
        let now = self.clock.now_ms() as i64;
        let decided = self.policy.with_tx(|tx| {
            if self.evaluate(tx, req, Leases::None)?.0 == Mode::Deny {
                return Ok((Mode::Deny, None));
            }
            let Some(task) = task.as_deref() else {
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
        let mode = match decided {
            Ok((Mode::Allow, grant_id)) => return Ok(Authorized { grant_id }),
            Ok((mode, _)) => mode,
            Err(e) => {
                log::error!(target: "pidroid::broker", "authorize failed closed: {e}");
                Mode::Deny
            }
        };
        Err(self.refusal(req, mode == Mode::Deny, ext, task.is_none()))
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
        // A capability approved only on its card gets no notice: nothing could grant it from
        // there, and the refused call already says `CapabilityRequired`.
        if !notice || denied || card_only(&capability) {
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

/// A redirect hop's pin ([`Broker::pin_hop`]): the address egress connects to, and whether
/// the hop is a local-network hop (its own card, Once only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HopAddr {
    pub ip: IpAddr,
    pub local: bool,
}

/// Whether a request is a pinned redirect hop ([`Broker::pin_hop`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HopPin {
    /// Not pinned.
    Public,
    /// Pinned.
    Pinned(HopAddr),
    /// A pinned hop whose stored address is missing or invalid: refused.
    Unpinned,
}

/// The pin stored on task `task_id`'s approvals for request JSON `rj`: a local-network one
/// first, else the newest with a pinned address.
fn stored_pin(c: &Connection, task_id: &str, rj: &str) -> Result<HopPin, PolicyError> {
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
        None => HopPin::Public,
        Some((local, ip)) => match ip.and_then(|ip| ip.parse::<IpAddr>().ok()) {
            Some(ip) => HopPin::Pinned(HopAddr { ip, local }),
            None => HopPin::Unpinned,
        },
    })
}

/// Whether `capability` is approved one use at a time on its approval card, never granted from
/// an Inbox notice (whose grant would cover every use, `Target::Any`): `device:intents.open`
/// (a link of any scheme; G2) and `device:share`. Their refusals add no notice.
pub(crate) fn card_only(capability: &str) -> bool {
    matches!(capability, "device:intents.open" | "device:share")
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
    }
}
