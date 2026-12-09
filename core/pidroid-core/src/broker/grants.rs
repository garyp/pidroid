//! Grants: what they cover, how they are stored, and which one decides a request
//! (Global Constraints, "Grant scopes" and "Precedence").

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};

use super::capability::{
    parse_capability, Capability, CapabilityRequest, DeviceOp, Mode, Params, ParsedCapability,
};
use super::{site, ApprovalId, Broker, BrokerError};
use crate::calendar::CalendarSet;
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError};

/// How long a [`GrantScope::OneHour`] grant lasts.
const ONE_HOUR_MS: u64 = 3_600_000;

/// What a grant's capability covers.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Every use of the capability.
    Any,
    /// `fs` paths equal to this one or below it (segment-wise: `/files/a` covers `/files/a/x`,
    /// never `/files/ab`).
    FsPrefix(String),
    /// Exactly these parameters.
    Exact(Params),
    /// `device:intents.open` uses whose `args.url` is an `http(s)` URL on this origin
    /// (canonical, as `net:` writes it). Only for that capability ([`validate_spec`]); an
    /// answer for `1 hour` or `Always` to an `http(s)` link mints it (G2, Task 15).
    Origin(String),
    /// `net` only, on the capability `net:<scheme>://<domain>[:port]` of a registrable domain
    /// ([`site::subdomain_origin`] of itself, [`validate_spec`]): any `net` page request whose
    /// URL has that scheme and port and whose host is `<domain>` or a subdomain of it with the
    /// same registrable domain. An `AllowSubdomains` answer mints it.
    Subdomains,
    /// `device:calendar.read` only ([`validate_spec`], P4), scoped to these calendars (P3, P6):
    /// a `list` request, or one whose `calendars` are absent or all in the set. The calendars
    /// a request reads are Rust's intersection of the set and its `calendars`. An allow answer
    /// to a calendar card mints it with the calendars picked on the card.
    Calendars(CalendarSet),
}

impl Target {
    /// Whether this target, on a grant of `grant_capability`, covers request `req`. Only a
    /// [`Target::Subdomains`] grant covers a request of another capability; every other target
    /// covers `req.params()` and leaves the capability to [`Grant::applies_to`].
    pub fn covers(&self, req: &CapabilityRequest, grant_capability: &Capability) -> bool {
        let params = req.params();
        match (self, params) {
            (Self::Any, _) => true,
            (Self::FsPrefix(prefix), Params::Fs { path }) => {
                let prefix = prefix.trim_end_matches('/');
                path.strip_prefix(prefix)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }
            (Self::FsPrefix(_), _) => false,
            (Self::Exact(p), params) => p == params,
            (Self::Origin(origin), Params::Device { args }) => args
                .get("url")
                .and_then(Value::as_str)
                .and_then(crate::device::http_origin)
                .is_some_and(|o| o == *origin),
            (Self::Origin(_), _) => false,
            (Self::Subdomains, Params::Net { url, .. }) => match grant_capability {
                Capability::Net { origin } => url::Url::parse(url)
                    .ok()
                    .and_then(|u| site::subdomain_origin(&u))
                    .is_some_and(|o| o == *origin),
                _ => false,
            },
            (Self::Subdomains, _) => false,
            (Self::Calendars(set), Params::Device { args }) => {
                *req.capability()
                    == (Capability::Device {
                        op: DeviceOp::CalendarRead,
                    })
                    && (args.get("tool").and_then(Value::as_str) == Some("list")
                        || crate::calendar::requested_ids(args)
                            .is_none_or(|ids| set.contains_all(&ids)))
            }
            (Self::Calendars(_), _) => false,
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Any => json!({"kind": "any"}),
            Self::FsPrefix(path) => json!({"kind": "prefix", "path": path}),
            Self::Exact(p) => json!({"kind": "exact", "params": params_json(p)}),
            Self::Origin(origin) => json!({"kind": "origin", "origin": origin}),
            Self::Subdomains => json!({"kind": "subdomains"}),
            Self::Calendars(set) => json!({"kind": "calendars", "calendars": set.0}),
        }
    }

    fn from_json(v: &Value) -> Result<Self, PolicyError> {
        match v["kind"].as_str() {
            Some("any") => Ok(Self::Any),
            Some("prefix") => Ok(Self::FsPrefix(str_field(v, "path")?)),
            Some("exact") => Ok(Self::Exact(params_from_json(&v["params"])?)),
            Some("origin") => Ok(Self::Origin(str_field(v, "origin")?)),
            Some("subdomains") => Ok(Self::Subdomains),
            Some("calendars") => {
                let calendars = BTreeMap::<String, String>::deserialize(&v["calendars"])
                    .map_err(|e| corrupt(format!("bad calendars in {v}: {e}")))?;
                Ok(Self::Calendars(CalendarSet(calendars)))
            }
            _ => Err(corrupt(format!("bad grant target {v}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantScope {
    /// A lease on one tool call (ruling O9): it covers every matching host call that names the
    /// call, from when its gate lets the call run until the call ends or [`LEASE_MS`] later,
    /// whichever comes first. Only an approval mints one.
    ///
    /// [`LEASE_MS`]: super::LEASE_MS
    Once,
    /// Valid for an hour from creation.
    OneHour,
    Always,
}

impl GrantScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::OneHour => "1h",
            Self::Always => "always",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self, PolicyError> {
        [Self::Once, Self::OneHour, Self::Always]
            .into_iter()
            .find(|g| g.as_str() == s)
            .ok_or_else(|| corrupt(format!("unknown grant scope {s:?}")))
    }
}

/// A stored grant.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub id: i64,
    pub capability: Capability,
    pub target: Target,
    pub mode: Mode,
    pub scope: GrantScope,
    pub created_ms: u64,
    /// For a lease: unset until its gate opens it, then when it expires.
    pub expires_ms: Option<u64>,
    /// A lease whose tool call has ended. No other grant is ever consumed.
    pub consumed: bool,
    /// The approval whose answer minted it; `None` when set from Settings.
    pub approval: Option<ApprovalId>,
}

impl Grant {
    /// Whether this grant decides `req` (preflight P1): a grant of `req`'s own capability whose
    /// target covers it, or a [`Target::Subdomains`] grant of another capability (the
    /// registrable domain's) that covers it. Any other grant of the registrable domain's
    /// capability (an exact site, a deny) never reaches a subdomain. `pinned`: `req` is a
    /// redirect hop pinned to a device's address (local-network or a same-origin hop inside
    /// one); a [`Target::Subdomains`] grant, made for a public site, never applies to it (Task 5
    /// review, Important 1).
    pub(crate) fn applies_to(&self, req: &CapabilityRequest, pinned: bool) -> bool {
        if pinned && self.target == Target::Subdomains {
            return false;
        }
        (self.capability == *req.capability() || self.target == Target::Subdomains)
            && self.target.covers(req, &self.capability)
    }
}

/// A grant to add.
#[derive(Debug, Clone, PartialEq)]
pub struct GrantSpec {
    pub capability: Capability,
    pub target: Target,
    pub mode: Mode,
    pub scope: GrantScope,
}

pub(crate) fn mode_str(m: Mode) -> &'static str {
    match m {
        Mode::Allow => "allow",
        Mode::Ask => "ask",
        Mode::Deny => "deny",
    }
}

fn parse_mode(s: &str) -> Result<Mode, PolicyError> {
    [Mode::Allow, Mode::Ask, Mode::Deny]
        .into_iter()
        .find(|m| mode_str(*m) == s)
        .ok_or_else(|| corrupt(format!("unknown grant mode {s:?}")))
}

fn corrupt(msg: String) -> PolicyError {
    PolicyError::Corrupt(msg)
}

fn str_field(v: &Value, name: &str) -> Result<String, PolicyError> {
    v[name]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| corrupt(format!("missing {name} in {v}")))
}

fn params_json(p: &Params) -> Value {
    serde_json::to_value(p).expect("params serialize")
}

fn params_from_json(v: &Value) -> Result<Params, PolicyError> {
    match Params::deserialize(v) {
        Ok(Params::Device { args }) if !args.is_object() => Err(corrupt(format!(
            "bad params {v}: device args must be an object"
        ))),
        Ok(Params::Mcp { args, .. }) if !args.is_object() => Err(corrupt(format!(
            "bad params {v}: mcp args must be an object"
        ))),
        // As [`CapabilityRequest::new`] stores it: compact, one reading, and read as `args`.
        Ok(Params::Mcp { args, args_text })
            if super::capability::compact_json(args_text.get()) != args_text.get()
                || crate::egress::mcp::parse_unique(args_text.get().as_bytes()).as_ref()
                    != Some(&args) =>
        {
            Err(corrupt(format!(
                "bad params {v}: mcp args_text does not read as its args"
            )))
        }
        Ok(p) => Ok(p),
        Err(e) => Err(corrupt(format!("bad params {v}: {e}"))),
    }
}

fn capability_from_str(s: &str) -> Result<Capability, PolicyError> {
    match parse_capability(s) {
        Ok(ParsedCapability::Capability(c)) => Ok(c),
        _ => Err(corrupt(format!("bad stored capability {s:?}"))),
    }
}

/// The canonical JSON of a request: object keys sorted (serde_json's map is a `BTreeMap`).
pub(crate) fn request_json(req: &CapabilityRequest) -> String {
    json!({"capability": req.capability().to_string(), "params": params_json(req.params())})
        .to_string()
}

pub(crate) fn request_from_json(s: &str) -> Result<CapabilityRequest, PolicyError> {
    let v: Value =
        serde_json::from_str(s).map_err(|e| corrupt(format!("bad request JSON: {e}")))?;
    CapabilityRequest::new(
        capability_from_str(&str_field(&v, "capability")?)?,
        params_from_json(&v["params"])?,
    )
    .map_err(|e| corrupt(format!("stored request: {e}")))
}

pub(crate) fn insert_grant(
    c: &Connection,
    spec: &GrantSpec,
    now_ms: u64,
    approval: Option<&ApprovalId>,
) -> Result<i64, PolicyError> {
    let expires = (spec.scope == GrantScope::OneHour).then(|| now_ms + ONE_HOUR_MS);
    c.execute(
        "INSERT INTO grants(capability, target_json, mode, scope, created_ms, expires_ms, approval) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            spec.capability.to_string(),
            spec.target.to_json().to_string(),
            mode_str(spec.mode),
            spec.scope.as_str(),
            now_ms as i64,
            expires.map(|e| e as i64),
            approval.map(|a| a.0.as_str()),
        ],
    )?;
    Ok(c.last_insert_rowid())
}

const GRANT_COLUMNS: &str =
    "id, capability, target_json, mode, scope, created_ms, expires_ms, consumed, approval";

type GrantRow = (
    i64,
    String,
    String,
    String,
    String,
    i64,
    Option<i64>,
    bool,
    Option<String>,
);

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<GrantRow> {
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
}

fn grant_from_row(row: GrantRow) -> Result<Grant, PolicyError> {
    let (id, cap, target, mode, scope, created, expires, consumed, approval) = row;
    let target: Value =
        serde_json::from_str(&target).map_err(|e| corrupt(format!("bad target JSON: {e}")))?;
    Ok(Grant {
        id,
        capability: capability_from_str(&cap)?,
        target: Target::from_json(&target)?,
        mode: parse_mode(&mode)?,
        scope: GrantScope::parse(&scope)?,
        created_ms: created as u64,
        expires_ms: expires.map(|e| e as u64),
        consumed,
        approval: approval.map(ApprovalId),
    })
}

fn query_grants(
    c: &Connection,
    filter: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<Grant>, PolicyError> {
    let mut stmt = c.prepare_cached(&format!("SELECT {GRANT_COLUMNS} FROM grants {filter}"))?;
    let rows = stmt.query_map(args, read_row)?;
    rows.map(|r| grant_from_row(r?)).collect()
}

/// Which `once` grants (leases, ruling O9) [`live_grants`] includes besides the lasting ones.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Leases<'a> {
    /// None: the request names no tool call.
    None,
    /// The opened leases of this tool call (a task id): a host call that names it.
    Opened(&'a str),
    /// Every lease of this tool call, opened or not: its `beforeTool` gate, which opens them.
    OfCall(&'a str),
}

impl<'a> Leases<'a> {
    /// The tool call (task id) these leases belong to, if any.
    pub(crate) fn task(self) -> Option<&'a str> {
        match self {
            Self::None => None,
            Self::Opened(call) | Self::OfCall(call) => Some(call),
        }
    }
}

/// The unconsumed, unexpired grants for `cap`: every lasting one, and the leases `leases`
/// selects. A lease is a `once` grant minted by an approval; it belongs to that approval's
/// task. A `once` grant without an approval belongs to no task and matches nothing.
pub(crate) fn live_grants(
    c: &Connection,
    cap: &Capability,
    now_ms: u64,
    leases: Leases<'_>,
) -> Result<Vec<Grant>, PolicyError> {
    let (call, unopened) = match leases {
        Leases::None => (None, false),
        Leases::Opened(call) => (Some(call), false),
        Leases::OfCall(call) => (Some(call), true),
    };
    query_grants(
        c,
        "WHERE capability = ?1 AND consumed = 0 AND (expires_ms IS NULL OR expires_ms > ?2) \
         AND (scope <> 'once' OR ((?4 OR expires_ms IS NOT NULL) \
              AND approval IN (SELECT id FROM approvals WHERE task_id = ?3)))",
        params![cap.to_string(), now_ms as i64, call, unopened],
    )
}

/// [`live_grants`] for request `req`: those of its capability and, for a `net` page request
/// whose registrable domain's origin ([`site::subdomain_origin`]) is another one, that origin's
/// too, where a [`Target::Subdomains`] grant lives; not for a `pinned` hop, to which no such
/// grant applies. [`decide`] keeps only the grants that apply ([`Grant::applies_to`]).
pub(crate) fn request_grants(
    c: &Connection,
    req: &CapabilityRequest,
    now_ms: u64,
    leases: Leases<'_>,
    pinned: bool,
) -> Result<Vec<Grant>, PolicyError> {
    let mut grants = live_grants(c, req.capability(), now_ms, leases)?;
    if let Some(domain) = subdomain_capability(req).filter(|_| !pinned) {
        grants.extend(live_grants(c, &domain, now_ms, leases)?);
    }
    Ok(grants)
}

/// The registrable domain's `net:` capability for a `net` page request on a subdomain of it;
/// `None` when the request's own origin is that one, or it has none.
fn subdomain_capability(req: &CapabilityRequest) -> Option<Capability> {
    let Params::Net { url, .. } = req.params() else {
        return None;
    };
    let origin = site::subdomain_origin(&url::Url::parse(url).ok()?)?;
    let capability = Capability::Net { origin };
    (capability != *req.capability()).then_some(capability)
}

pub(crate) fn grant_by_id(c: &Connection, id: i64) -> Result<Option<Grant>, PolicyError> {
    Ok(query_grants(c, "WHERE id = ?1", [id])?.into_iter().next())
}

/// Precedence (Global Constraints): a live capability-wide deny wins; otherwise an allow
/// covering the request, a lasting one before a lease, newest first; otherwise a
/// capability-wide ask; otherwise `None`, and the default decides. Deny and ask grants are
/// always capability-wide ([`GrantAdmin::set`]). Only grants that apply to `req`
/// ([`Grant::applies_to`]) count, so of the registrable domain's grants
/// ([`request_grants`]) only a [`Target::Subdomains`] allow can decide a subdomain's request,
/// and none a `pinned` hop's.
pub(crate) fn decide<'a>(
    grants: &'a [Grant],
    req: &CapabilityRequest,
    pinned: bool,
) -> Option<&'a Grant> {
    let applicable = |mode: Mode| {
        grants
            .iter()
            .filter(move |g| g.mode == mode && g.applies_to(req, pinned))
    };
    applicable(Mode::Deny)
        .next()
        .or_else(|| applicable(Mode::Allow).max_by_key(|g| (g.scope != GrantScope::Once, g.id)))
        .or_else(|| applicable(Mode::Ask).next())
}

/// The checks [`GrantAdmin::set`] applies to a grant before storing it (and a restore to every
/// grant it keeps): no `Once` grant (only an approval mints a lease, ruling O9), a canonical
/// capability, an `Exact` target that is a valid normalized use of it, an `Origin` target only
/// for `device:intents.open` with a canonical origin, a `Subdomains` target only for the
/// `net:` origin of a registrable domain ([`site::subdomain_origin`]), deny or ask grants
/// capability-wide only (ruling O3), and no capability-wide allow of a
/// [`card_only`](super::card_only) capability (its uses are approved on their cards; a
/// capability-wide deny is fine). An allow of a [`calendar_scoped`](super::calendar_scoped)
/// capability has a [`Target::Calendars`] target, and only it may (P4): a valid set
/// ([`CalendarSet::check`]).
pub(crate) fn validate_spec(spec: &GrantSpec) -> Result<(), BrokerError> {
    let invalid = |why: String| Err(BrokerError::InvalidGrant(why));
    if spec.scope == GrantScope::Once {
        return invalid("only an approval mints a once lease".into());
    }
    if spec.mode != Mode::Allow && spec.target != Target::Any {
        return invalid("a deny or ask grant must be capability-wide".into());
    }
    let name = spec.capability.to_string();
    if spec.mode == Mode::Allow && spec.target == Target::Any && super::card_only(&name) {
        return invalid(format!(
            "{name} is allowed one use at a time, never capability-wide"
        ));
    }
    if !matches!(parse_capability(&name), Ok(ParsedCapability::Capability(c)) if c == spec.capability)
    {
        return invalid(format!("capability {name:?} is not canonical"));
    }
    if let Target::Origin(origin) = &spec.target {
        let open = Capability::Device {
            op: super::capability::DeviceOp::IntentsOpen,
        };
        if spec.capability != open {
            return invalid(format!("an origin target is only for {open}, not {name}"));
        }
        let canonical = crate::device::http_origin(&format!("{origin}/"));
        if canonical.as_deref() != Some(origin.as_str()) {
            return invalid(format!("{origin:?} is not a canonical http(s) origin"));
        }
    }
    if let Target::Calendars(set) = &spec.target {
        if !super::calendar_scoped(&name) {
            return invalid(format!(
                "a calendars target is only for device:calendar.read, not {name}"
            ));
        }
        set.check().map_err(BrokerError::InvalidGrant)?;
    } else if spec.mode == Mode::Allow && super::calendar_scoped(&name) {
        return invalid(format!("{name} is allowed for chosen calendars only"));
    }
    if spec.target == Target::Subdomains && !is_subdomain_capability(&spec.capability) {
        return invalid(format!(
            "{name} is not a registrable domain's origin: it cannot cover subdomains"
        ));
    }
    if let Target::Exact(p) = &spec.target {
        match CapabilityRequest::new(spec.capability.clone(), p.clone()) {
            Ok(r) if r.params() == p => {}
            _ => {
                return invalid(format!(
                    "parameters {p:?} are not a normalized use of {name}"
                ))
            }
        }
    }
    Ok(())
}

/// Whether `capability` is a `net:` origin that a [`Target::Subdomains`] grant may be stored
/// on: its own [`site::subdomain_origin`], so never a public suffix (`net:https://github.io`)
/// nor a subdomain, an IP literal or a local name.
fn is_subdomain_capability(capability: &Capability) -> bool {
    let Capability::Net { origin } = capability else {
        return false;
    };
    url::Url::parse(&format!("{origin}/"))
        .ok()
        .and_then(|u| site::subdomain_origin(&u))
        .is_some_and(|o| o == *origin)
}

/// Grant management for the trusted UI only (spec §7.3: changing grants is core-only).
pub struct GrantAdmin {
    pub(crate) broker: Arc<Broker>,
}

impl GrantAdmin {
    /// Every stored grant, consumed and expired ones included, oldest first.
    pub fn list(&self) -> Result<Vec<Grant>, PolicyError> {
        self.broker
            .policy
            .with_tx(|tx| query_grants(tx, "ORDER BY id", []))
    }

    /// Adds a grant and returns its id. Refuses a `Once` grant (only an approval mints a
    /// lease, ruling O9), a non-canonical capability, an `Exact` target whose parameters are
    /// not a valid normalized use of it, and a deny or ask grant that is not capability-wide
    /// (ruling O3).
    pub fn set(&self, spec: GrantSpec) -> Result<i64, BrokerError> {
        validate_spec(&spec)?;
        let now = self.broker.clock.now_ms();
        let id = self
            .broker
            .policy
            .with_tx(|tx| insert_grant(tx, &spec, now, None))?;
        self.broker.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::GrantSet {
                capability: spec.capability.to_string(),
                mode: mode_str(spec.mode).into(),
                scope: spec.scope.as_str().into(),
            },
        });
        Ok(id)
    }

    /// Removes grant `id`. Revoking an unknown id does nothing.
    pub fn revoke(&self, id: i64) -> Result<(), PolicyError> {
        let removed = self.broker.policy.with_tx(|tx| {
            let g = grant_by_id(tx, id)?;
            tx.execute("DELETE FROM grants WHERE id = ?1", [id])?;
            Ok(g)
        })?;
        if let Some(g) = removed {
            self.broker.policy.record(AuditEvent {
                ext: None,
                kind: AuditKind::GrantRevoked {
                    capability: g.capability.to_string(),
                },
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::capability::{DeviceOp, FsOp, Mount};

    fn open(url: &str) -> Params {
        Params::Device {
            args: json!({ "url": url }),
        }
    }

    /// Whether `t` on the capability a use with `params` needs covers that use.
    fn covers(t: &Target, params: Params) -> bool {
        let cap = match params {
            Params::Fs { .. } => Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Read,
            },
            _ => Capability::Device {
                op: DeviceOp::IntentsOpen,
            },
        };
        t.covers(&CapabilityRequest::new(cap.clone(), params).unwrap(), &cap)
    }

    #[test]
    fn origin_target() {
        let t = Target::Origin("https://a.example".into());
        assert!(covers(&t, open("https://a.example/x?y")));
        assert!(covers(&t, open("HTTPS://A.EXAMPLE:443/")));
        assert!(!covers(&t, open("http://a.example/x")));
        assert!(!covers(&t, open("https://a.example.evil/x")));
        assert!(!covers(&t, open("mailto:a@a.example")));
        assert!(!covers(
            &t,
            Params::Fs {
                path: "/files".into()
            }
        ));
        assert_eq!(Target::from_json(&t.to_json()).unwrap(), t);
        let spec = |capability, origin: &str| GrantSpec {
            capability,
            target: Target::Origin(origin.into()),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        };
        let device = Capability::Device {
            op: DeviceOp::IntentsOpen,
        };
        assert!(validate_spec(&spec(device.clone(), "https://a.example")).is_ok());
        assert!(validate_spec(&spec(device.clone(), "https://A.example")).is_err());
        assert!(validate_spec(&spec(device, "mailto:x")).is_err());
        let share = Capability::Device {
            op: DeviceOp::Share,
        };
        assert!(validate_spec(&spec(share, "https://a.example")).is_err());
    }
}
