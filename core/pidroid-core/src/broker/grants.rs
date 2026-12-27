//! Grants: what they cover, how they are stored, and which one decides a request (Phase 6
//! design "Grants", "Matching", "Precedence"; B1, B2, B5, B35).
//!
//! A grant is a verb and a path, matched `prefix`, `exact` or `files` ([`path::covers`]), with a mode
//! (allow, ask, deny), a scope (`once`, `conversation`, `1h`, `always`), the conversation of a
//! `conversation` grant (a thread root id), a label (an item grant's display name), and, on a
//! Once lease only, the pin of its card's arguments ([`Request::args_text`]).

use std::borrow::Cow;
use std::sync::Arc;

use rusqlite::{params, Connection};

use super::capability::{fs_default, Mode, Mount};
use super::named;
use super::path::{self, Match, ResourcePath, Root, Verb};
use super::request::Request;
use super::{ApprovalId, Broker, BrokerError};
use crate::device::decl;
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError};

/// How long a [`GrantScope::OneHour`] grant lasts.
const ONE_HOUR_MS: u64 = 3_600_000;

/// Longest grant label, in characters.
pub(crate) const MAX_LABEL_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantScope {
    /// A lease on one tool call (ruling O9): it covers every matching host call that names the
    /// call, from when its gate lets the call run until the call ends or [`LEASE_MS`] later,
    /// whichever comes first. Only an approval mints one.
    ///
    /// [`LEASE_MS`]: super::LEASE_MS
    Once,
    /// Host calls attributed to one conversation thread ([`Grant::conversation`]), until
    /// revoked.
    Conversation,
    /// Like [`GrantScope::Conversation`], for an hour from creation.
    OneHour,
    Always,
}

impl GrantScope {
    /// Whether a grant of this scope names the conversation thread it applies to.
    pub(crate) fn in_conversation(self) -> bool {
        matches!(self, Self::Conversation | Self::OneHour)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Conversation => "conversation",
            Self::OneHour => "1h",
            Self::Always => "always",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self, PolicyError> {
        [Self::Once, Self::Conversation, Self::OneHour, Self::Always]
            .into_iter()
            .find(|g| g.as_str() == s)
            .ok_or_else(|| corrupt(format!("unknown grant scope {s:?}")))
    }
}

/// Which requests on its path a grant is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantKind {
    /// Those not marked [`Request::always_ask`]. A deny or ask grant of this kind decides
    /// marked requests too.
    Plain,
    /// The marked requests that name no permission ([`Request::named`]), and no other request.
    Marked,
    /// The requests that name permission `key` of extension `ext`, and no other request.
    Named { ext: String, key: String },
}

impl GrantKind {
    /// The kind of grant that lasting-allows `req`.
    pub(crate) fn of(req: &Request) -> Self {
        match req.named() {
            Some(n) => Self::Named {
                ext: n.ext,
                key: n.key,
            },
            None if req.always_ask() => Self::Marked,
            None => Self::Plain,
        }
    }
}

/// The stored `match_kind` of a grant: its path match, or `marked` or `named:<ext>:<key>` for
/// those kinds, which match their path exactly.
fn match_kind(matching: Match, kind: &GrantKind) -> Cow<'static, str> {
    match kind {
        GrantKind::Plain => matching.as_str().into(),
        GrantKind::Marked => "marked".into(),
        GrantKind::Named { ext, key } => format!("named:{ext}:{key}").into(),
    }
}

/// [`match_kind`] read back; `None` for text it never writes.
fn parse_match_kind(s: &str) -> Option<(Match, GrantKind)> {
    if s == "marked" {
        return Some((Match::Exact, GrantKind::Marked));
    }
    if let Some(rest) = s.strip_prefix("named:") {
        let (ext, key) = rest.split_once(':')?;
        let kind = GrantKind::Named {
            ext: ext.to_owned(),
            key: key.to_owned(),
        };
        return (named::is_ext(ext) && named::is_key(key)).then_some((Match::Exact, kind));
    }
    Match::parse(s).map(|m| (m, GrantKind::Plain))
}

/// A stored grant.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub id: i64,
    pub verb: Verb,
    pub path: ResourcePath,
    pub matching: Match,
    pub kind: GrantKind,
    /// A Once lease's pin: the [`Request::args_text`] of its card's request, which decides
    /// what the lease covers ([`Request::covered_by_pin`]). Only a lease has one (B1).
    pub args_pin: Option<String>,
    pub mode: Mode,
    pub scope: GrantScope,
    /// The thread root id of a [`GrantScope::Conversation`] or [`GrantScope::OneHour`] grant;
    /// `None` for every other scope.
    pub conversation: Option<String>,
    /// An item grant's display name, from its card.
    pub label: Option<String>,
    pub created_ms: u64,
    /// For a lease: unset until its gate opens it, then when it expires.
    pub expires_ms: Option<u64>,
    /// A lease whose tool call has ended. No other grant is ever consumed.
    pub consumed: bool,
    /// The approval whose answer minted it; `None` when set from Settings.
    pub approval: Option<ApprovalId>,
}

impl Grant {
    /// How it matches, as stored: the path match, or the kind of always-ask grant.
    pub fn match_text(&self) -> String {
        match_kind(self.matching, &self.kind).into_owned()
    }

    /// Whether this grant decides `req`: the same verb, and its path covers `req`'s
    /// [target](Request::target) ([`path::covers`]). `pinned`: `req` is a redirect hop pinned to
    /// a device's address, to which a "site and subdomains" grant (the domain form), made for a
    /// public site, never applies (Task 5 review, Important 1). `thread`: the thread root the
    /// host call is attributed to; a grant that names a conversation applies only to it. An args pin
    /// applies only to the requests it covers ([`Request::covered_by_pin`]).
    pub(crate) fn applies_to(&self, req: &Request, pinned: bool, thread: Option<&str>) -> bool {
        self.applies_at(req, req.target(), pinned, thread)
    }

    /// [`Grant::applies_to`] with `target` in place of `req`'s target: an item path of a
    /// request on a choices source's items op, which decides it item by item.
    pub(crate) fn applies_at(
        &self,
        req: &Request,
        target: &ResourcePath,
        pinned: bool,
        thread: Option<&str>,
    ) -> bool {
        if self.verb != req.verb() {
            return false;
        }
        // An exact grant is one path, not the files in it.
        if self.matching == Match::Exact && req.is_folder() {
            return false;
        }
        if self.matching == Match::Files && req.removes() {
            return false;
        }
        // A schedule's allow is for its own path alone: one on the conversation's path,
        // whatever its match, is for reminders, never for the agent runs below it.
        if self.mode == Mode::Allow && self.path.root() == Root::Schedules && self.path != *target {
            return false;
        }
        if pinned && self.matching == Match::Prefix && self.path.is_domain_form() {
            return false;
        }
        if self.conversation.is_some() && self.conversation.as_deref() != thread {
            return false;
        }
        if self
            .args_pin
            .as_deref()
            .is_some_and(|pin| !req.covered_by_pin(pin))
        {
            return false;
        }
        // An always-ask request is allowed only by the lease minted for it (its pin is the
        // request's text, mark included) or by the lasting grant of its own kind, which in turn
        // covers no other request. A deny or ask grant applies as ever.
        let unpinned_allow = self.mode == Mode::Allow && self.args_pin.is_none();
        match &self.kind {
            GrantKind::Plain if req.always_ask() && unpinned_allow => return false,
            GrantKind::Plain => {}
            kind if GrantKind::of(req) != *kind => return false,
            _ => {}
        }
        path::covers(&self.path, self.matching, target)
    }

    /// Whether this is a lease: a `once` grant (an approval minted it).
    pub(crate) fn is_lease(&self) -> bool {
        self.scope == GrantScope::Once
    }
}

/// A grant to add from Settings, a notice or a restore (never a lease).
#[derive(Debug, Clone, PartialEq)]
pub struct GrantSpec {
    pub verb: Verb,
    pub path: ResourcePath,
    pub matching: Match,
    pub kind: GrantKind,
    pub mode: Mode,
    pub scope: GrantScope,
    /// The thread root id, with [`GrantScope::Conversation`] and [`GrantScope::OneHour`] only.
    pub conversation: Option<String>,
    pub label: Option<String>,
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

/// Stores `spec` (with `args_pin` on a lease), minted by `approval` when an answer minted it.
pub(crate) fn insert_grant(
    c: &Connection,
    spec: &GrantSpec,
    args_pin: Option<&str>,
    now_ms: u64,
    approval: Option<&ApprovalId>,
) -> Result<i64, PolicyError> {
    let expires = (spec.scope == GrantScope::OneHour).then(|| now_ms + ONE_HOUR_MS);
    c.execute(
        "INSERT INTO grants(verb, path, match_kind, args_pin, mode, scope, conversation, label, \
         created_ms, expires_ms, approval) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            spec.verb.as_str(),
            spec.path.as_str(),
            match_kind(spec.matching, &spec.kind),
            args_pin,
            mode_str(spec.mode),
            spec.scope.as_str(),
            spec.conversation,
            spec.label,
            now_ms as i64,
            expires.map(|e| e as i64),
            approval.map(|a| a.0.as_str()),
        ],
    )?;
    Ok(c.last_insert_rowid())
}

const GRANT_COLUMNS: &str = "id, verb, path, match_kind, args_pin, mode, scope, conversation, \
     label, created_ms, expires_ms, consumed, approval";

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Grant, PolicyError>> {
    let (verb, path, matching, mode, scope): (String, String, String, String, String) =
        (r.get(1)?, r.get(2)?, r.get(3)?, r.get(5)?, r.get(6)?);
    let id: i64 = r.get(0)?;
    let args_pin: Option<String> = r.get(4)?;
    let conversation: Option<String> = r.get(7)?;
    let label: Option<String> = r.get(8)?;
    let created: i64 = r.get(9)?;
    let expires: Option<i64> = r.get(10)?;
    let consumed: bool = r.get(11)?;
    let approval: Option<String> = r.get(12)?;
    Ok((|| {
        let (matching, kind) =
            parse_match_kind(&matching).ok_or_else(|| corrupt(format!("grant {id}'s match")))?;
        Ok(Grant {
            id,
            verb: Verb::parse(&verb).ok_or_else(|| corrupt(format!("grant {id}'s verb")))?,
            path: path::parse(&path).map_err(|e| corrupt(format!("grant {id}'s path: {e}")))?,
            matching,
            kind,
            args_pin,
            mode: parse_mode(&mode)?,
            scope: GrantScope::parse(&scope)?,
            conversation,
            label,
            created_ms: created as u64,
            expires_ms: expires.map(|e| e as u64),
            consumed,
            approval: approval.map(ApprovalId),
        })
    })())
}

fn query_grants(
    c: &Connection,
    filter: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<Grant>, PolicyError> {
    let mut stmt = c.prepare_cached(&format!("SELECT {GRANT_COLUMNS} FROM grants {filter}"))?;
    let rows = stmt.query_map(args, read_row)?;
    rows.map(|r| r?).collect()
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

/// The unconsumed, unexpired grants of `verb` on one of `paths` (a request target's
/// [candidate prefixes](ResourcePath::candidate_prefixes)): every lasting one (a `conversation`
/// grant only of `thread`), and the leases `leases` selects. A lease is a `once` grant minted
/// by an approval; it belongs to that approval's task. A `once` grant without an approval
/// belongs to no task and matches nothing.
pub(crate) fn live_grants(
    c: &Connection,
    verb: Verb,
    paths: &[String],
    now_ms: u64,
    leases: Leases<'_>,
    thread: Option<&str>,
) -> Result<Vec<Grant>, PolicyError> {
    let paths = serde_json::to_string(paths).expect("strings serialize");
    live_where(
        c,
        "path IN (SELECT value FROM json_each(?2))",
        verb,
        paths,
        now_ms,
        leases,
        thread,
    )
}

/// [`live_grants`] of `verb` on a path strictly below `root` (`<root>/…`): the item grants of
/// a choices source, oldest first.
pub(crate) fn live_grants_below(
    c: &Connection,
    verb: Verb,
    root: &ResourcePath,
    now_ms: u64,
    leases: Leases<'_>,
    thread: Option<&str>,
) -> Result<Vec<Grant>, PolicyError> {
    let prefix = format!("{root}/");
    live_where(
        c,
        "substr(path, 1, length(?2)) = ?2",
        verb,
        prefix,
        now_ms,
        leases,
        thread,
    )
}

/// The live grants of `verb` whose path passes `path_filter` (on `?2`, `path_arg`).
fn live_where(
    c: &Connection,
    path_filter: &str,
    verb: Verb,
    path_arg: String,
    now_ms: u64,
    leases: Leases<'_>,
    thread: Option<&str>,
) -> Result<Vec<Grant>, PolicyError> {
    let (call, unopened) = match leases {
        Leases::None => (None, false),
        Leases::Opened(call) => (Some(call), false),
        Leases::OfCall(call) => (Some(call), true),
    };
    query_grants(
        c,
        &format!(
            "WHERE verb = ?1 AND {path_filter} AND consumed = 0 \
             AND (expires_ms IS NULL OR expires_ms > ?3) \
             AND (conversation IS NULL OR conversation = ?6) \
             AND (scope <> 'once' OR ((?5 OR expires_ms IS NOT NULL) \
                  AND approval IN (SELECT id FROM approvals WHERE task_id = ?4))) ORDER BY id"
        ),
        params![
            verb.as_str(),
            path_arg,
            now_ms as i64,
            call,
            unopened,
            thread
        ],
    )
}

/// [`live_grants`] for request `req`: those of its verb on a path that may cover its target.
/// [`decide`] keeps only the grants that apply ([`Grant::applies_to`]).
pub(crate) fn request_grants(
    c: &Connection,
    req: &Request,
    now_ms: u64,
    leases: Leases<'_>,
    thread: Option<&str>,
) -> Result<Vec<Grant>, PolicyError> {
    live_grants(
        c,
        req.verb(),
        &req.target().candidate_prefixes(),
        now_ms,
        leases,
        thread,
    )
}

pub(crate) fn grant_by_id(c: &Connection, id: i64) -> Result<Option<Grant>, PolicyError> {
    Ok(query_grants(c, "WHERE id = ?1", [id])?.into_iter().next())
}

/// Precedence (design "Precedence"): a live deny that applies wins; else an allow that applies,
/// a lasting one (`always`, `1h`, `conversation` of the host call's thread) before a lease,
/// newest first; else an ask grant that applies; else `None`, and the default decides. Only
/// grants that apply to `req` ([`Grant::applies_to`]) count.
pub(crate) fn decide<'a>(
    grants: &'a [Grant],
    req: &Request,
    pinned: bool,
    thread: Option<&str>,
) -> Option<&'a Grant> {
    decide_at(grants, req, req.target(), pinned, thread)
}

/// [`decide`] for `req` at `target` (an item path, [`Grant::applies_at`]).
pub(crate) fn decide_at<'a>(
    grants: &'a [Grant],
    req: &Request,
    target: &ResourcePath,
    pinned: bool,
    thread: Option<&str>,
) -> Option<&'a Grant> {
    let applicable = |mode: Mode| {
        grants
            .iter()
            .filter(move |g| g.mode == mode && g.applies_at(req, target, pinned, thread))
    };
    applicable(Mode::Deny)
        .next()
        .or_else(|| applicable(Mode::Allow).max_by_key(|g| (!g.is_lease(), g.id)))
        .or_else(|| applicable(Mode::Ask).next())
}

/// Whether `verb` applies to paths of `root` at all (the design's namespace table).
fn verb_fits(root: Root, verb: Verb) -> bool {
    match root {
        Root::Fs => verb != Verb::Call,
        Root::Net => verb != Verb::Write,
        Root::Mcp | Root::Model | Root::Ext => verb == Verb::Call,
        Root::Ui | Root::Schedules => verb == Verb::Write,
        Root::Device => true,
    }
}

/// The checks every grant passes before it is stored (Settings, a notice, a restore; design
/// "Rules `validate_spec` keeps or gains", B5, B35, P19):
/// - only an approval mints a lease, so no `once` scope here;
/// - a `conversation` grant names its thread (a conversation id), and only it names one;
/// - the verb applies to the path's root;
/// - deny and ask grants only at a family root, by prefix, apart from a deny of scheduled agent
///   runs ([`path::schedule_runs`]) and a deny of an extension's named permission, at that
///   permission's exact path;
/// - a "site and subdomains" path (the domain form) only by prefix;
/// - no allow where the default is a final deny (`write /fs/inbox`, …);
/// - device: a path under a declared source; a source that is never granted lasting (share)
///   takes no lasting allow; a source with choices is allowed only on its item paths, exactly
///   an item and never its root or below an item (B35); a source whose ops use a templated path
///   (`/device/open`) only below its root (P19); any other source only at its root;
/// - a label is card-safe and at most [`MAX_LABEL_CHARS`] characters.
pub(crate) fn validate_spec(spec: &GrantSpec) -> Result<(), BrokerError> {
    check_spec(spec).map_err(BrokerError::InvalidGrant)
}

fn check_spec(spec: &GrantSpec) -> Result<(), String> {
    let (verb, p) = (spec.verb, &spec.path);
    let what = format!("{verb} {p}");
    match (spec.scope, &spec.conversation) {
        (GrantScope::Once, _) => return Err("only an approval mints a once lease".into()),
        (s, None) if s.in_conversation() => {
            return Err(format!(
                "a {} grant of {what} names no conversation",
                s.as_str()
            ))
        }
        (s, Some(c))
            if s.in_conversation() && !crate::ui::conversation::valid_conversation_id(c) =>
        {
            return Err(format!("{c:?} is not a conversation id"))
        }
        (GrantScope::Always, Some(_)) => {
            return Err(format!(
                "only a conversation or 1h grant names a conversation, not an {} one",
                spec.scope.as_str()
            ))
        }
        _ => {}
    }
    if let Some(label) = &spec.label {
        if label.chars().any(super::capability::card_unsafe)
            || label.chars().count() > MAX_LABEL_CHARS
        {
            return Err(format!(
                "a label is at most {MAX_LABEL_CHARS} characters with no control or format \
                 character"
            ));
        }
    }
    check_kind(spec, &what)?;
    let root = p.root();
    if !verb_fits(root, verb) {
        return Err(format!("{verb} does not apply to {p}"));
    }
    let family = p.family_root();
    // A deny of a named permission is of that permission alone (`check_kind`).
    let named = matches!(spec.kind, GrantKind::Named { .. });
    if spec.mode != Mode::Allow && !named {
        // Below a schedule's family root there is only its run path.
        let runs = root == Root::Schedules && spec.mode == Mode::Deny;
        if (*p != family && !runs) || spec.matching != Match::Prefix {
            return Err(format!(
                "a deny or ask grant is only at a family root ({verb} {family}), by prefix"
            ));
        }
        return check_device_family(&family, verb).map(|_| ());
    }
    if spec.matching == Match::Files && (root != Root::Fs || p.contents_of().is_some()) {
        return Err(format!("{what} does not cover the files of a folder"));
    }
    if p.is_domain_form() && spec.matching != Match::Prefix {
        return Err(format!("{what} covers subdomains only by prefix"));
    }
    match root {
        Root::Fs => {
            let mount = p
                .vfs_path()
                .and_then(|v| Mount::parse(&format!("/{}", v[1..].split('/').next()?)));
            if mount.is_none_or(|m| fs_default(m, verb) == Mode::Deny) {
                return Err(format!("{what} is never allowed"));
            }
        }
        Root::Device => check_device_allow(spec, &family, &what)?,
        Root::Schedules if !spec.scope.in_conversation() => {
            return Err(format!("{what} is allowed in one conversation at a time"))
        }
        Root::Schedules | Root::Net | Root::Mcp | Root::Model | Root::Ui | Root::Ext => {}
    }
    Ok(())
}

/// The rules of a grant's kind: one for requests asked about every time is of one network
/// address, or of one named permission's own `/ext` path, and allows, or for a named permission
/// denies, it; and nothing else allows an `/ext` path.
fn check_kind(spec: &GrantSpec, what: &str) -> Result<(), String> {
    let p = &spec.path;
    let fits = match &spec.kind {
        GrantKind::Plain => {
            return match spec.mode {
                Mode::Allow if p.root() == Root::Ext => {
                    Err(format!("only its own card allows {what}"))
                }
                _ => Ok(()),
            }
        }
        GrantKind::Marked => p.root() == Root::Net,
        GrantKind::Named { ext, key } => {
            named::is_ext(ext)
                && named::is_key(key)
                && (p.root() == Root::Net || path::ext(ext, key).is_ok_and(|own| own == *p))
        }
    };
    let mode_fits = match &spec.kind {
        GrantKind::Named { .. } => spec.mode != Mode::Ask,
        _ => spec.mode == Mode::Allow,
    };
    if !fits || !mode_fits || spec.matching != Match::Exact {
        return Err(format!(
            "only an allow of one network address, or an allow or deny of an extension's own \
             permission, is for requests asked about every time, not {what}"
        ));
    }
    Ok(())
}

/// The declared source at device family root `family`, whose ops include `verb`.
fn check_device_family(
    family: &ResourcePath,
    verb: Verb,
) -> Result<Option<&'static decl::Source>, String> {
    if family.root() != Root::Device {
        return Ok(None);
    }
    let src = decl::sources()
        .get(family.as_str())
        .ok_or_else(|| format!("{family} is not a device source"))?;
    if !src.ops.values().any(|op| op.verb == verb) {
        return Err(format!("{family} has no {verb} op"));
    }
    Ok(Some(src))
}

fn check_device_allow(spec: &GrantSpec, family: &ResourcePath, what: &str) -> Result<(), String> {
    let src = check_device_family(family, spec.verb)?.expect("a device family root");
    let p = &spec.path;
    if !src.lasting {
        return Err(format!(
            "{what} is allowed one use at a time on its card, never lasting"
        ));
    }
    if let Some(choices) = &src.choices {
        let item = decl::item_of(src, p);
        let exact = item
            .as_ref()
            .is_some_and(|id| choices.item_path.replace("{id}", id) == p.as_str());
        if !exact {
            return Err(format!(
                "{what}: {} is allowed only on its items ({}), never its root or below an item",
                src.path, choices.item_path
            ));
        }
        return Ok(());
    }
    let templated = src
        .ops
        .values()
        .any(|op| matches!(op.resource, decl::Resource::Path(_)));
    match (templated, p == family) {
        (true, true) => Err(format!(
            "{what}: {} is allowed only below its root, for what it opens",
            src.path
        )),
        (false, false) => Err(format!("{what}: {} is allowed only at its root", src.path)),
        _ => Ok(()),
    }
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

    /// Adds a grant and returns its id, after [`validate_spec`].
    pub fn set(&self, spec: GrantSpec) -> Result<i64, BrokerError> {
        validate_spec(&spec)?;
        if spec.kind != GrantKind::Plain {
            return Err(BrokerError::InvalidGrant(
                "only the answer to its own card allows a request that is asked about every time"
                    .into(),
            ));
        }
        let now = self.broker.clock.now_ms();
        let id = self
            .broker
            .policy
            .with_tx(|tx| insert_grant(tx, &spec, None, now, None))?;
        self.broker.policy.record(AuditEvent {
            ext: None,
            kind: grant_set_audit(&spec),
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
            self.revoked(g);
        }
        Ok(())
    }

    /// Removes every `conversation` and `1h` grant of thread `thread` (Settings' "Revoke all", P25) in
    /// one transaction, each audited `GrantRevoked`; grants of other threads and every other
    /// scope stay. Returns how many it removed.
    pub fn revoke_thread(&self, thread: &str) -> Result<usize, PolicyError> {
        let removed = self.broker.policy.with_tx(|tx| {
            let grants = query_grants(tx, "WHERE conversation = ?1 ORDER BY id", [thread])?;
            tx.execute("DELETE FROM grants WHERE conversation = ?1", [thread])?;
            Ok(grants)
        })?;
        let n = removed.len();
        for g in removed {
            self.revoked(g);
        }
        Ok(n)
    }

    /// Removes every permission of extension `ext`: its `named:<ext>:` grants and those below
    /// `/ext/<ext>`, each audited `GrantRevoked`.
    pub(crate) fn revoke_extension(&self, ext: &str) -> Result<(), PolicyError> {
        let kind = format!("named:{ext}:");
        let path = format!("/ext/{ext}");
        let below = format!("{path}/");
        let matching = "WHERE substr(match_kind, 1, length(?1)) = ?1 OR path = ?2 \
                        OR substr(path, 1, length(?3)) = ?3";
        let removed = self.broker.policy.with_tx(|tx| {
            let params = [&kind, &path, &below];
            let grants = query_grants(tx, &format!("{matching} ORDER BY id"), params)?;
            tx.execute(&format!("DELETE FROM grants {matching}"), params)?;
            Ok(grants)
        })?;
        for g in removed {
            self.revoked(g);
        }
        Ok(())
    }

    /// Audits the removal of `g`.
    fn revoked(&self, g: Grant) {
        self.broker.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::GrantRevoked {
                verb: g.verb.as_str().into(),
                path: g.path.to_string(),
                r#match: g.match_text(),
                mode: mode_str(g.mode).into(),
                scope: g.scope.as_str().into(),
                conversation: g.conversation,
            },
        });
    }
}

/// The `GrantSet` audit row of `spec`.
pub(crate) fn grant_set_audit(spec: &GrantSpec) -> AuditKind {
    AuditKind::GrantSet {
        verb: spec.verb.as_str().into(),
        path: spec.path.to_string(),
        r#match: match_kind(spec.matching, &spec.kind).into(),
        mode: mode_str(spec.mode).into(),
        scope: spec.scope.as_str().into(),
        conversation: spec.conversation.clone(),
    }
}
