//! Capabilities: their names, the requests that carry them, and their default modes
//! (spec §6.3, §7.3).
//!
//! A capability's string form (`fs:/files:write`, `net:https://a.example`, …) is what grants
//! and audit rows store. A [`CapabilityRequest`] is a capability plus the parameters of one
//! use, converted from the schema's [`wire`] types after validation and normalization.

use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, OnceLock, RwLock};

use serde_json::value::RawValue;
use serde_json::Value;

use super::wire;

/// The schema, for the approval-card templates (its variants' descriptions).
const SCHEMA: &str = include_str!("../../../schema/capabilities.schema.json");

/// The reserved prefix of core-only names, which are never grantable.
const CORE_PREFIX: &str = "core:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mount {
    Files,
    Inbox,
    Workspace,
    Extensions,
    /// The user's picked document trees (spec §7.4), served by a
    /// [`SharedFs`](crate::vfs::SharedFs) provider; nothing of it is on disk under `<data>`.
    Shared,
    /// The bundled docs, examples, skills and package sources, unpacked from the core's
    /// embedded archive ([`crate::resources`]); read-only.
    Resources,
}

impl Mount {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Files => "/files",
            Self::Inbox => "/inbox",
            Self::Workspace => "/workspace",
            Self::Extensions => "/extensions",
            Self::Shared => "/shared",
            Self::Resources => "/resources",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            Self::Files,
            Self::Inbox,
            Self::Workspace,
            Self::Extensions,
            Self::Shared,
            Self::Resources,
        ]
        .into_iter()
        .find(|m| m.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FsOp {
    Read,
    Write,
}

impl FsOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [Self::Read, Self::Write]
            .into_iter()
            .find(|o| o.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceOp {
    Share,
    IntentsOpen,
    NotifyPost,
    /// The read-only calendar tools (Phase 6); `args.tool` names which.
    CalendarRead,
}

impl DeviceOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Share => "share",
            Self::IntentsOpen => "intents.open",
            Self::NotifyPost => "notify.post",
            Self::CalendarRead => "calendar.read",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            Self::Share,
            Self::IntentsOpen,
            Self::NotifyPost,
            Self::CalendarRead,
        ]
        .into_iter()
        .find(|o| o.as_str() == s)
    }
}

/// A grantable capability. Its fields are validated: names are [identifiers](is_identifier)
/// and a `net` origin is in normalized form, so [`Display`](fmt::Display) and
/// [`parse_capability`] round-trip.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Capability {
    Fs { mount: Mount, op: FsOp },
    Net { origin: String },
    Secret { name: String },
    Surface,
    Device { op: DeviceOp },
    Model { provider: String },
    Mcp { server: String, tool: String },
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fs { mount, op } => write!(f, "fs:{}:{}", mount.as_str(), op.as_str()),
            Self::Net { origin } => write!(f, "net:{origin}"),
            Self::Secret { name } => write!(f, "secret:{name}:inject"),
            Self::Surface => f.write_str("surface:write"),
            Self::Device { op } => write!(f, "device:{}", op.as_str()),
            Self::Model { provider } => write!(f, "model:{provider}"),
            Self::Mcp { server, tool } => write!(f, "mcp:{server}/{tool}"),
        }
    }
}

/// A parsed capability name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedCapability {
    Capability(Capability),
    /// A reserved `core:` name (`core:grants`, …), held whole. Never grantable.
    CoreOnly(String),
}

#[derive(Debug, thiserror::Error)]
#[error("invalid capability: {0}")]
pub struct CapabilityParseError(pub String);

fn err(msg: impl Into<String>) -> CapabilityParseError {
    CapabilityParseError(msg.into())
}

/// The rule for secret names, model providers and MCP server and tool names:
/// 1–128 bytes of `[A-Za-z0-9._-]`. It keeps capability strings unambiguous (no `:` or `/`).
pub(crate) fn is_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn identifier(what: &str, s: &str) -> Result<String, CapabilityParseError> {
    if is_identifier(s) {
        Ok(s.to_owned())
    } else {
        Err(err(format!(
            "{what} {s:?} must be 1-128 characters of [A-Za-z0-9._-]"
        )))
    }
}

/// Whether the trusted approval card must not show `c`: a control character (Cc), a Unicode
/// format character (Cf: bidi overrides, zero-width characters, …) or a line or paragraph
/// separator (Zl, Zp). Each could make the card read differently from what it holds.
pub fn card_unsafe(c: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory as G};
    c.is_control()
        || matches!(
            get_general_category(c),
            G::Format | G::LineSeparator | G::ParagraphSeparator
        )
}

/// Refuses [card-unsafe](card_unsafe) characters: the URL parser would silently drop some
/// (tab, newline), and values reach the trusted card text.
fn no_card_unsafe_chars<'a>(what: &str, s: &'a str) -> Result<&'a str, CapabilityParseError> {
    if s.chars().any(card_unsafe) {
        Err(err(format!(
            "{what} {s:?} contains a control or format character"
        )))
    } else {
        Ok(s)
    }
}

/// Parses an `http`/`https` URL without credentials or a trailing-dot host.
pub(crate) fn parse_http_url(what: &str, s: &str) -> Result<url::Url, CapabilityParseError> {
    let bad = |why: &str| err(format!("{what} {s:?} {why}"));
    let url = url::Url::parse(no_card_unsafe_chars(what, s)?).map_err(|e| bad(&e.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(bad("is not http(s)"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("has credentials"));
    }
    if url.host_str().is_none_or(|h| h.ends_with('.')) {
        return Err(bad("has no host or a trailing-dot host"));
    }
    Ok(url)
}

/// Canonicalizes an `http`/`https` origin (lowercase, default port dropped, no trailing `/`).
/// A path must normalize to `/`; a query or fragment is refused.
pub(crate) fn normalize_origin(s: &str) -> Result<String, CapabilityParseError> {
    let url = parse_http_url("origin", s)?;
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err(err(format!("{s:?} is not an origin")));
    }
    Ok(url.origin().ascii_serialization())
}

/// Parses a capability name: the inverse of [`Capability`]'s `Display`, plus `core:` names.
pub fn parse_capability(s: &str) -> Result<ParsedCapability, CapabilityParseError> {
    if let Some(rest) = s.strip_prefix(CORE_PREFIX) {
        return if is_identifier(rest) {
            Ok(ParsedCapability::CoreOnly(s.to_owned()))
        } else {
            Err(err(format!("bad core name {s:?}")))
        };
    }
    let (kind, rest) = s
        .split_once(':')
        .ok_or_else(|| err(format!("{s:?} has no kind")))?;
    let cap = match kind {
        "fs" => {
            let (mount, op) = rest
                .rsplit_once(':')
                .ok_or_else(|| err(format!("bad fs capability {s:?}")))?;
            Capability::Fs {
                mount: Mount::parse(mount)
                    .ok_or_else(|| err(format!("unknown mount {mount:?}")))?,
                op: FsOp::parse(op).ok_or_else(|| err(format!("unknown fs op {op:?}")))?,
            }
        }
        // Stored names are canonical; anything else is not a name this code wrote.
        "net" if normalize_origin(rest)? == rest => Capability::Net {
            origin: rest.to_owned(),
        },
        "net" => return Err(err(format!("origin {rest:?} is not canonical"))),
        "secret" => {
            let name = rest
                .strip_suffix(":inject")
                .ok_or_else(|| err(format!("{s:?} must end in :inject")))?;
            Capability::Secret {
                name: identifier("secret name", name)?,
            }
        }
        "surface" if rest == "write" => Capability::Surface,
        "device" => Capability::Device {
            op: DeviceOp::parse(rest).ok_or_else(|| err(format!("unknown device op {rest:?}")))?,
        },
        "model" => Capability::Model {
            provider: identifier("model provider", rest)?,
        },
        "mcp" => {
            let (server, tool) = rest
                .split_once('/')
                .ok_or_else(|| err(format!("{s:?} must be mcp:<server>/<tool>")))?;
            Capability::Mcp {
                server: identifier("MCP server", server)?,
                tool: identifier("MCP tool", tool)?,
            }
        }
        _ => return Err(err(format!("unknown capability {s:?}"))),
    };
    Ok(ParsedCapability::Capability(cap))
}

/// The parameters of one use of a capability. Stored (grants, approvals) as JSON tagged by
/// `kind`: `{"kind":"fs","path":…}`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Params {
    None,
    /// The normalized path, inside the capability's mount.
    Fs {
        path: String,
    },
    /// A declared URL (normalized, on the origin) and its uppercased method (default `GET`).
    /// A `net` request without a URL has [`Params::None`]: origin scope.
    Net {
        method: String,
        url: String,
    },
    /// The action's arguments (an object; empty when absent).
    Device {
        args: Value,
    },
    /// An MCP tool call's arguments (an object; `{}` when absent on the wire). Only Rust builds
    /// an `mcp` request with [`Params::None`] (capability scope).
    ///
    /// `args_text` is their source text as sent (W3 C4, "shown equals granted"): the
    /// `tools/call` body's raw `arguments` (egress), or the gate declaration's raw `args`;
    /// [`CapabilityRequest::new`] keeps it compact ([`compact_json`]) and checks that it holds
    /// no repeated key and reads as `args`. The card shows it ([`card_arguments`]), so an
    /// integer no `f64` holds shows as written, and [`Target::Exact`](super::Target::Exact)
    /// compares it: a "Once" lease covers exactly the text its card showed, key order
    /// included. Stored as a JSON string, so no number in it is ever re-read as a float.
    Mcp {
        args: Value,
        #[serde(with = "raw_text")]
        args_text: Box<RawValue>,
    },
}

impl PartialEq for Params {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) => true,
            (Self::Fs { path: a }, Self::Fs { path: b }) => a == b,
            (
                Self::Net { method: m, url: u },
                Self::Net {
                    method: m2,
                    url: u2,
                },
            ) => m == m2 && u == u2,
            (Self::Device { args: a }, Self::Device { args: b }) => a == b,
            // The text decides (a lease matches on it); `args` is what it reads as.
            (
                Self::Mcp {
                    args: a,
                    args_text: t,
                },
                Self::Mcp {
                    args: b,
                    args_text: t2,
                },
            ) => t.get() == t2.get() && a == b,
            _ => false,
        }
    }
}

impl Params {
    /// The `mcp` parameters of arguments `args` (an object), with `args` as `serde_json`
    /// writes them as their text: for a request Rust builds itself, or a test.
    pub fn mcp(args: Value) -> Self {
        let args_text = serde_json::value::to_raw_value(&args).expect("a Value serializes");
        Self::Mcp { args, args_text }
    }
}

/// `Params::Mcp::args_text` stored as a JSON string of its text.
mod raw_text {
    use serde::{Deserialize, Deserializer, Serializer};
    use serde_json::value::RawValue;

    #[allow(clippy::borrowed_box)]
    pub fn serialize<S: Serializer>(v: &Box<RawValue>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(v.get())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Box<RawValue>, D::Error> {
        RawValue::from_string(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// JSON text `s` without the whitespace between its tokens: the strings, numbers and escapes
/// as written (no value is parsed). `s` is valid JSON.
pub(crate) fn compact_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut in_string, mut escaped) = (false, false);
    for c in s.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            if c == '"' {
                in_string = true;
            }
            out.push(c);
        }
    }
    out
}

/// A validated request: a capability and the parameters of one use. Its fields are private,
/// so every request went through [`CapabilityRequest::new`]: the capability is canonical, an
/// `fs` path is normalized and inside the capability's mount, and a `net` URL is normalized
/// and on the capability's origin.
#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityRequest {
    capability: Capability,
    params: Params,
}

impl CapabilityRequest {
    /// Validates and normalizes a request. This is the only way to build one.
    pub fn new(capability: Capability, params: Params) -> Result<Self, CapabilityParseError> {
        let name = capability.to_string();
        match parse_capability(&name) {
            Ok(ParsedCapability::Capability(c)) if c == capability => {}
            _ => return Err(err(format!("capability {name:?} is not canonical"))),
        }
        let params = match (&capability, params) {
            (Capability::Fs { mount, .. }, Params::Fs { path }) => {
                let path = normalize_path(&path)?;
                let m = mount.as_str();
                if !(path == m || path.strip_prefix(m).is_some_and(|r| r.starts_with('/'))) {
                    return Err(err(format!("path {path:?} is outside {m}")));
                }
                Params::Fs { path }
            }
            (Capability::Net { .. }, Params::None) => Params::None,
            (Capability::Net { origin }, Params::Net { method, url }) => {
                if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphabetic()) {
                    return Err(err(format!("bad HTTP method {method:?}")));
                }
                let parsed = parse_http_url("url", &url)?;
                if parsed.origin().ascii_serialization() != *origin {
                    return Err(err(format!("URL {url:?} is not on {origin}")));
                }
                Params::Net {
                    method: method.to_ascii_uppercase(),
                    url: parsed.to_string(),
                }
            }
            // The card shows these arguments: each op's rules ([`crate::device::validate`]).
            (Capability::Device { op }, Params::Device { args }) => {
                crate::device::validate(*op, &args)
                    .map_err(|why| err(format!("device:{} arguments: {why}", op.as_str())))?;
                Params::Device { args }
            }
            (Capability::Mcp { .. }, Params::Mcp { args, args_text }) => {
                if !args.is_object() {
                    return Err(err(format!("{name} arguments must be an object")));
                }
                // The card shows the text: it must read one way only, and as `args`.
                let text = compact_json(args_text.get());
                if crate::egress::mcp::parse_unique(text.as_bytes()).as_ref() != Some(&args) {
                    return Err(err(format!(
                        "{name} arguments repeat a key or do not match their text"
                    )));
                }
                let args_text = RawValue::from_string(text).map_err(|e| err(e.to_string()))?;
                Params::Mcp { args, args_text }
            }
            (
                Capability::Secret { .. }
                | Capability::Surface
                | Capability::Model { .. }
                | Capability::Mcp { .. },
                Params::None,
            ) => Params::None,
            (_, p) => return Err(err(format!("parameters {p:?} do not fit {name}"))),
        };
        Ok(Self { capability, params })
    }

    pub fn capability(&self) -> &Capability {
        &self.capability
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    pub fn into_parts(self) -> (Capability, Params) {
        (self.capability, self.params)
    }
}

/// Resolves `.` and `..` lexically and collapses repeated `/`. The path must be absolute,
/// without NUL, and must not climb above `/`.
fn normalize_path(path: &str) -> Result<String, CapabilityParseError> {
    no_card_unsafe_chars("path", path)?;
    if !path.starts_with('/') {
        return Err(err(format!("path {path:?} must be absolute")));
    }
    crate::vfs::path::resolve_dots(
        path,
        |_| Ok(()),
        || err(format!("path {path:?} climbs above /")),
    )
}

impl TryFrom<wire::CapabilityRequest> for CapabilityRequest {
    type Error = CapabilityParseError;

    /// Maps the wire shape onto a capability and raw parameters; [`CapabilityRequest::new`]
    /// does all validation and normalization.
    fn try_from(w: wire::CapabilityRequest) -> Result<Self, Self::Error> {
        use wire::CapabilityRequest as W;
        let (capability, params) = match w {
            W::Fs { mount, op, path } => {
                let mount = match mount {
                    wire::Mount::Files => Mount::Files,
                    wire::Mount::Inbox => Mount::Inbox,
                    wire::Mount::Workspace => Mount::Workspace,
                    wire::Mount::Extensions => Mount::Extensions,
                    wire::Mount::Shared => Mount::Shared,
                    wire::Mount::Resources => Mount::Resources,
                };
                let op = match op {
                    wire::FsOp::Read => FsOp::Read,
                    wire::FsOp::Write => FsOp::Write,
                };
                (
                    Capability::Fs { mount, op },
                    Params::Fs {
                        path: path.to_string(),
                    },
                )
            }
            W::Net {
                origin,
                method,
                url,
            } => {
                let origin = normalize_origin(&origin)?;
                // Spec §7.3 step 4: parameters are matched only when declared; without a URL
                // the request is decided at origin scope.
                let params = match (url, method) {
                    (None, None) => Params::None,
                    (None, Some(_)) => return Err(err("a net method needs a url")),
                    (Some(u), method) => Params::Net {
                        method: method.map_or_else(|| "GET".to_owned(), |m| m.to_string()),
                        url: u.to_string(),
                    },
                };
                (Capability::Net { origin }, params)
            }
            W::Secret { name } => (
                Capability::Secret {
                    name: identifier("secret name", &name)?,
                },
                Params::None,
            ),
            W::Surface => (Capability::Surface, Params::None),
            W::Device { op, args } => {
                let op = match op {
                    wire::DeviceOp::Share => DeviceOp::Share,
                    wire::DeviceOp::IntentsOpen => DeviceOp::IntentsOpen,
                    wire::DeviceOp::NotifyPost => DeviceOp::NotifyPost,
                    wire::DeviceOp::CalendarRead => DeviceOp::CalendarRead,
                };
                (
                    Capability::Device { op },
                    Params::Device {
                        args: Value::Object(args),
                    },
                )
            }
            W::Model { provider } => (
                Capability::Model {
                    provider: identifier("model provider", &provider)?,
                },
                Params::None,
            ),
            // Always the call's arguments, absent meaning `{}` (as `device`): a "Once" answer
            // binds exactly them (plan 2e decision 2), never capability scope.
            W::Mcp { server, tool, args } => (
                Capability::Mcp {
                    server: identifier("MCP server", &server)?,
                    tool: identifier("MCP tool", &tool)?,
                },
                Params::mcp(Value::Object(args)),
            ),
        };
        Self::new(capability, params)
    }
}

impl CapabilityRequest {
    /// A request from its wire JSON text `text` (the gate's declaration, as the runtime wrote
    /// it), as [`TryFrom`] converts it, except that an `mcp` request's `args_text` is the
    /// declaration's raw `args` (`{}` when absent), so its card shows them as written.
    pub(crate) fn from_wire_text(text: &str) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        struct RawArgs {
            args: Option<Box<RawValue>>,
        }
        let w: wire::CapabilityRequest = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let wire::CapabilityRequest::Mcp { server, tool, args } = w else {
            return Self::try_from(w).map_err(|e| e.to_string());
        };
        let raw: RawArgs = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let args_text = match raw.args {
            Some(t) => t,
            None => RawValue::from_string("{}".into()).expect("valid JSON"),
        };
        Self::new(
            Capability::Mcp {
                server: identifier("MCP server", &server).map_err(|e| e.to_string())?,
                tool: identifier("MCP tool", &tool).map_err(|e| e.to_string())?,
            },
            Params::Mcp {
                args: Value::Object(args),
                args_text,
            },
        )
        .map_err(|e| e.to_string())
    }
}

/// How a capability is decided when no grant applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Allow,
    Ask,
    Deny,
}

/// The configuration the default modes depend on.
#[derive(Debug, Default)]
pub struct Defaults {
    /// The usable model providers; `model:<provider>` is allowed for these only. Replaced whole
    /// ([`Broker::set_model_providers`](super::Broker::set_model_providers)), so a check sees
    /// the old list or the new one, never half of a change (C19).
    pub model_providers: RwLock<Arc<Vec<String>>>,
    /// `(server, tool)` pairs whose server annotates the tool read-only, set at run time
    /// ([`Broker::set_mcp_read_only`](super::Broker::set_mcp_read_only)) and read per check.
    pub read_only_mcp_tools: RwLock<Vec<(String, String)>>,
    /// Origin → the saved keys requests to it can use, for a `net` card (spec C22); set at run
    /// time ([`Broker::set_key_notes`](super::Broker::set_key_notes)).
    pub key_notes: KeyNoteLookup,
}

impl Defaults {
    /// The model providers now.
    pub fn model_providers(&self) -> Arc<Vec<String>> {
        self.model_providers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Origin → the names of the saved keys requests to it can use (spec C22): names only, never a
/// value. `Agent::start` installs one over the live egress bindings
/// ([`crate::egress::key_note_names`]).
pub type KeyNotes = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// The broker's [`KeyNotes`]; until one is set, every origin has none.
#[derive(Default)]
pub struct KeyNoteLookup(RwLock<Option<KeyNotes>>);

impl fmt::Debug for KeyNoteLookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyNoteLookup")
    }
}

impl super::Broker {
    /// Replaces the lookup a `net` card's [`PendingApproval::uses_keys`] is read from when the
    /// card is filed.
    ///
    /// [`PendingApproval::uses_keys`]: super::PendingApproval::uses_keys
    pub fn set_key_notes(&self, f: KeyNotes) {
        *self
            .defaults
            .key_notes
            .0
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    /// The saved keys a card for `req` names: the lookup of a `net` request's origin; none for
    /// any other capability.
    pub(super) fn uses_keys(&self, req: &CapabilityRequest) -> Vec<String> {
        let Capability::Net { origin } = req.capability() else {
            return Vec::new();
        };
        let lookup = self
            .defaults
            .key_notes
            .0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        lookup.map(|f| f(origin)).unwrap_or_default()
    }
}

/// The spec §7.3 default for a capability. Anything not in the table is denied.
pub fn default_mode(cap: &Capability, d: &Defaults) -> Mode {
    use Mode::*;
    match cap {
        Capability::Fs { mount, op } => match (mount, op) {
            // `/extensions` read: every installed version, read only (plan 2d Task 7, owner
            // answer 10); only the trusted install flow writes there.
            (Mount::Workspace, _)
            | (Mount::Files, FsOp::Read)
            | (Mount::Inbox, FsOp::Read)
            | (Mount::Resources, FsOp::Read)
            | (Mount::Extensions, FsOp::Read) => Allow,
            (Mount::Files, FsOp::Write) | (Mount::Shared, _) => Ask,
            (Mount::Inbox, FsOp::Write)
            | (Mount::Extensions, FsOp::Write)
            | (Mount::Resources, FsOp::Write) => Deny,
        },
        Capability::Net { .. } => Ask,
        // Toward the secret's own origins only; the placeholder rule enforces that.
        Capability::Secret { .. } => Allow,
        Capability::Surface => Allow,
        Capability::Device {
            op: DeviceOp::Share | DeviceOp::IntentsOpen | DeviceOp::CalendarRead,
        } => Ask,
        Capability::Device {
            op: DeviceOp::NotifyPost,
        } => Allow,
        Capability::Model { provider } if d.model_providers().contains(provider) => Allow,
        Capability::Model { .. } => Deny,
        Capability::Mcp { server, tool }
            if d.read_only_mcp_tools
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|(s, t)| s == server && t == tool) =>
        {
            Allow
        }
        Capability::Mcp { .. } => Ask,
    }
}

/// The card templates by `kind`, read from the schema's variant descriptions.
fn templates() -> &'static [(String, String)] {
    static T: OnceLock<Vec<(String, String)>> = OnceLock::new();
    T.get_or_init(|| {
        let schema: Value = serde_json::from_str(SCHEMA).expect("capability schema is JSON");
        schema["definitions"]["CapabilityRequest"]["oneOf"]
            .as_array()
            .expect("CapabilityRequest is a oneOf")
            .iter()
            .map(|v| {
                let kind = v["properties"]["kind"]["const"]
                    .as_str()
                    .expect("variant has a const kind");
                let desc = v["description"]
                    .as_str()
                    .expect("variant has a description");
                (kind.to_owned(), desc.to_owned())
            })
            .collect()
    })
}

/// The approval card's fields for `req`, in card order: `net` gives its origin first, then the
/// method and URL of the use; `fs` gives the path (the mount when the use names none), the op
/// and the mount; `device` its op, then the action's `path`, `url`, `title` and `text` (F4) or
/// a calendar read's `tool`, `range` and `query` (P14);
/// `mcp` its server and tool, then the call's `arguments` ([`card_arguments`]); every other
/// kind its capability's own fields.
pub fn card_fields(req: &CapabilityRequest) -> Vec<(&'static str, String)> {
    match (&req.capability, &req.params) {
        (Capability::Fs { mount, op }, params) => {
            let path = match params {
                Params::Fs { path } => path.clone(),
                _ => mount.as_str().to_owned(),
            };
            vec![
                ("path", path),
                ("op", op.as_str().to_owned()),
                ("mount", mount.as_str().to_owned()),
            ]
        }
        (Capability::Net { origin }, params) => {
            let mut f = vec![("origin", origin.clone())];
            if let Params::Net { method, url } = params {
                f.extend([("method", method.clone()), ("url", url.clone())]);
            }
            f
        }
        (Capability::Secret { name }, _) => vec![("name", name.clone())],
        (Capability::Surface, _) => vec![],
        // F4: `op`, then `path`, `url`, `title` and `text` when present, `text` cut for the card;
        // a calendar read's `tool`, `range` and `query` (P14).
        (Capability::Device { op }, params) => {
            let mut f = vec![("op", op.as_str().to_owned())];
            if let Params::Device { args } = params {
                f.extend(crate::device::card_fields(args));
            }
            f
        }
        (Capability::Model { provider }, _) => vec![("provider", provider.clone())],
        (Capability::Mcp { server, tool }, params) => {
            let mut f = vec![("server", server.clone()), ("tool", tool.clone())];
            if let Params::Mcp { args_text, .. } = params {
                f.push(("arguments", card_arguments(args_text)));
            }
            f
        }
    }
}

/// The card shows an MCP call's `arguments` cut after this many characters, with
/// `… (<n> characters)` after them ([`card_arguments`]).
pub const CARD_ARGUMENTS_CHARS: usize = 2000;

/// An MCP call's arguments as its card shows them (W3 C4): their source text `args_text`,
/// compacted without parsing a value ([`compact_json`]: an integer no `f64` holds shows as
/// written, an escape as written), [card-unsafe](card_unsafe) characters replaced by U+FFFD,
/// and past [`CARD_ARGUMENTS_CHARS`] cut there, with `… (<n> characters)` after it (as a
/// device text, [`crate::device`]).
pub fn card_arguments(args_text: &RawValue) -> String {
    let json = compact_json(args_text.get());
    let shown = |c: char| if card_unsafe(c) { '\u{FFFD}' } else { c };
    let n = json.chars().count();
    let mut out: String = json.chars().take(CARD_ARGUMENTS_CHARS).map(shown).collect();
    if n > CARD_ARGUMENTS_CHARS {
        out.push_str(&format!("… ({n} characters)"));
    }
    out
}

/// The schema `kind` of `c`'s request variant.
fn kind_of(c: &Capability) -> &'static str {
    match c {
        Capability::Fs { .. } => "fs",
        Capability::Net { .. } => "net",
        Capability::Secret { .. } => "secret",
        Capability::Surface => "surface",
        Capability::Device { .. } => "device",
        Capability::Model { .. } => "model",
        Capability::Mcp { .. } => "mcp",
    }
}

/// The approval-card text: the variant's schema template (of its `" | "`-separated
/// alternatives, the first whose fields are all given) with each `{field}` of [`card_fields`]
/// filled in, first letter capitalized.
pub fn card_description(req: &CapabilityRequest) -> String {
    let owned = card_fields(req);
    let fields: Vec<(&str, &str)> = owned.iter().map(|(n, v)| (*n, v.as_str())).collect();
    fill_card_template(kind_of(&req.capability), &fields).expect("every kind has a template")
}

/// The card text of a request of schema `kind` with `fields` (name, value), as
/// [`card_description`] writes it; `None` for an unknown kind. The extension install card
/// describes a capability declaration with it, its placeholders (`{args.path}`) shown as
/// written.
pub(crate) fn fill_card_template(kind: &str, fields: &[(&str, &str)]) -> Option<String> {
    let templates = templates()
        .iter()
        .find(|(k, _)| k == kind)
        .map(|(_, t)| t.as_str())?;
    // Alternatives, most specific first: the first whose fields are all given.
    let given = |t: &str| {
        t.split('{').skip(1).all(|p| {
            p.split_once('}')
                .is_some_and(|(name, _)| fields.iter().any(|(n, _)| *n == name))
        })
    };
    let template = templates
        .split(" | ")
        .find(|t| given(t))
        .unwrap_or(templates);
    // One pass, so a value is never itself searched for placeholders.
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        text.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let field = after.find('}').and_then(|close| {
            let name = &after[..close];
            fields
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v, close))
        });
        match field {
            Some((value, close)) => {
                text.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                text.push('{');
                rest = after;
            }
        }
    }
    text.push_str(rest);
    let mut chars = text.chars();
    Some(match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => text,
    })
}

/// The host a `net` card names: the URL's host, then `:<port>` when the URL gives one that is
/// not the scheme's default (the URL is normalized, so only such a port is explicit).
fn card_host(url: &url::Url) -> Option<String> {
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// The card's one line ([`card_what`]) and where its parts are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardWhat {
    /// "`<tool>` wants to …".
    pub text: String,
    /// The byte range of the tool's name in `text`, which the card sets apart as code: the
    /// name is the caller's, so it must never read as part of Rust's sentence.
    pub tool: std::ops::Range<usize>,
    /// The byte range of the text to show bold: the host (or, for a `net` request without a
    /// URL, the origin) the request goes to; `None` when the line names none.
    pub host: Option<std::ops::Range<usize>>,
}

/// The card's one line, "`<tool>` wants to …", and the places of the tool and of the host in
/// it. The places are Rust's, so a host that also appears earlier in the line (a tool named
/// like it) is never the part shown bold. `pinned` is the address egress pinned a hop to a
/// device on the local network to (or any hop pinned to one): the line says so, and names the
/// host `<host> (<pinned IP>)`.
pub fn card_what(tool: &str, req: &CapabilityRequest, pinned: Option<IpAddr>) -> CardWhat {
    let local = pinned.is_some();
    let with_host = |lead: String, host: &str| {
        let start = lead.len();
        (format!("{lead}{host}"), Some(start..start + host.len()))
    };
    let (text, host) = match (&req.capability, &req.params) {
        (Capability::Net { .. }, Params::Net { method, url }) => {
            let host = url::Url::parse(url)
                .ok()
                .as_ref()
                .and_then(card_host)
                .unwrap_or_else(|| url.clone());
            let host = match pinned {
                Some(ip) => pinned_text(&host, ip),
                None => host,
            };
            let action = if method == "GET" {
                "open a page on".to_owned()
            } else {
                format!("send a {method} request to")
            };
            let place = if local {
                " a device on your local network:"
            } else {
                ""
            };
            with_host(format!("{tool} wants to {action}{place} "), &host)
        }
        (Capability::Net { origin }, _) => {
            with_host(format!("{tool} wants to connect to "), origin)
        }
        _ => {
            let description = card_description(req);
            let mut chars = description.chars();
            let lowered: String = match chars.next() {
                Some(c) => c.to_lowercase().chain(chars).collect(),
                None => description,
            };
            (format!("{tool} wants to {lowered}"), None)
        }
    };
    CardWhat {
        text,
        tool: 0..tool.len(),
        host,
    }
}

/// `<text> (<ip>)`: a host or URL with the address egress pinned its hop to (Copy, W3 C4).
fn pinned_text(text: &str, ip: IpAddr) -> String {
    format!("{text} ({ip})")
}

/// The card's detail fields, under its line ([`card_what`]): a `net` request with a URL gives
/// the URL, once (`<url> (<pinned IP>)` on a hop pinned to `pinned`); a `device` request its
/// [`card_fields`] but `op` (the line names the action); an `mcp` request with arguments its
/// `arguments` (the line names the server and tool); every other kind none (the line says it
/// all).
pub fn card_details(
    req: &CapabilityRequest,
    pinned: Option<IpAddr>,
) -> Vec<(&'static str, String)> {
    match (&req.capability, &req.params) {
        (Capability::Net { .. }, Params::Net { url, .. }) => vec![(
            "url",
            match pinned {
                Some(ip) => pinned_text(url, ip),
                None => url.clone(),
            },
        )],
        (Capability::Device { .. }, _) => card_fields(req)
            .into_iter()
            .filter(|(name, _)| *name != "op")
            .collect(),
        (Capability::Mcp { .. }, Params::Mcp { args_text, .. }) => {
            vec![("arguments", card_arguments(args_text))]
        }
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn get(url: &str) -> CapabilityRequest {
        net(url, "GET")
    }

    fn net(url: &str, method: &str) -> CapabilityRequest {
        let origin = url::Url::parse(url).unwrap().origin().ascii_serialization();
        CapabilityRequest::new(
            Capability::Net { origin },
            Params::Net {
                method: method.into(),
                url: url.into(),
            },
        )
        .unwrap()
    }

    /// The line and its bold part; the tool's range always holds the tool, at the start.
    fn what(tool: &str, req: &CapabilityRequest, pinned: Option<&str>) -> (String, Option<String>) {
        let w = card_what(tool, req, pinned.map(|ip| ip.parse().unwrap()));
        assert_eq!(w.tool, 0..tool.len(), "{}", w.text);
        assert_eq!(&w.text[w.tool.clone()], tool);
        let bold = w.host.map(|r| w.text[r].to_owned());
        (w.text, bold)
    }

    /// Each row of the card's Copy table.
    #[test]
    fn card_what_lines() {
        let google = get("https://www.google.com/search?q=x");
        let cases = [
            (
                what("web_fetch", &google, None),
                "web_fetch wants to open a page on www.google.com",
                Some("www.google.com"),
            ),
            (
                what(
                    "web_fetch",
                    &net("https://api.example.com/v1", "post"),
                    None,
                ),
                "web_fetch wants to send a POST request to api.example.com",
                Some("api.example.com"),
            ),
            (
                what(
                    "web_fetch",
                    &get("http://nas.example/admin"),
                    Some("192.168.1.5"),
                ),
                "web_fetch wants to open a page on a device on your local network: \
                 nas.example (192.168.1.5)",
                Some("nas.example (192.168.1.5)"),
            ),
            (
                what(
                    "web_fetch",
                    &net("http://192.168.1.5/x", "PUT"),
                    Some("192.168.1.5"),
                ),
                "web_fetch wants to send a PUT request to a device on your local network: \
                 192.168.1.5 (192.168.1.5)",
                Some("192.168.1.5 (192.168.1.5)"),
            ),
            // An explicit port is part of the host; a default one is not.
            (
                what("fetch", &get("https://example.com:8443/a"), None),
                "fetch wants to open a page on example.com:8443",
                Some("example.com:8443"),
            ),
            (
                what("fetch", &get("https://example.com:443/a"), None),
                "fetch wants to open a page on example.com",
                Some("example.com"),
            ),
            (
                what(
                    "fetch",
                    &CapabilityRequest::new(
                        Capability::Net {
                            origin: "https://a.example".into(),
                        },
                        Params::None,
                    )
                    .unwrap(),
                    None,
                ),
                "fetch wants to connect to https://a.example",
                Some("https://a.example"),
            ),
            (
                what(
                    "write",
                    &CapabilityRequest::new(
                        Capability::Fs {
                            mount: Mount::Files,
                            op: FsOp::Write,
                        },
                        Params::Fs {
                            path: "/files/notes.md".into(),
                        },
                    )
                    .unwrap(),
                    None,
                ),
                "write wants to write files at /files/notes.md",
                None,
            ),
            (
                what(
                    "open_url",
                    &CapabilityRequest::new(
                        Capability::Device {
                            op: DeviceOp::IntentsOpen,
                        },
                        Params::Device {
                            args: json!({"url": "https://example.com/a"}),
                        },
                    )
                    .unwrap(),
                    None,
                ),
                "open_url wants to use the device action intents.open",
                None,
            ),
        ];
        for ((line, bold), want, want_bold) in cases {
            assert_eq!(line, want);
            assert_eq!(bold.as_deref(), want_bold, "{line}");
        }
    }

    /// The bold range is the host's own place, not the first text that matches it: a tool
    /// named like the host keeps its name plain (preflight P19).
    #[test]
    fn card_what_bolds_the_host_not_the_tool() {
        let w = card_what(
            "nas",
            &get("http://nas/"),
            Some("10.0.0.9".parse().unwrap()),
        );
        let line = w.text;
        assert_eq!(
            line,
            "nas wants to open a page on a device on your local network: nas (10.0.0.9)"
        );
        let range = w.host.unwrap();
        assert_eq!(&line[range.clone()], "nas (10.0.0.9)");
        assert_eq!(range.end, line.len());
        assert_eq!(w.tool, 0..3);
    }

    #[test]
    fn card_details_fields() {
        assert_eq!(
            card_details(&get("https://www.google.com/search?q=x"), None),
            [("url", "https://www.google.com/search?q=x".to_owned())]
        );
        let origin_only = CapabilityRequest::new(
            Capability::Net {
                origin: "https://a.example".into(),
            },
            Params::None,
        )
        .unwrap();
        assert_eq!(card_details(&origin_only, None), []);
        assert_eq!(
            card_details(
                &get("http://nas.example/a"),
                Some("fd00::7".parse().unwrap())
            ),
            [("url", "http://nas.example/a (fd00::7)".to_owned())]
        );
        let link = CapabilityRequest::new(
            Capability::Device {
                op: DeviceOp::IntentsOpen,
            },
            Params::Device {
                args: json!({"url": "https://example.com/a"}),
            },
        )
        .unwrap();
        assert_eq!(
            card_details(&link, None),
            [
                ("scheme", "https".to_owned()),
                ("origin", "https://example.com".to_owned()),
                ("url", "https://example.com/a".to_owned()),
            ]
        );
        let write = CapabilityRequest::new(
            Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Write,
            },
            Params::Fs {
                path: "/files/notes.md".into(),
            },
        )
        .unwrap();
        assert_eq!(card_details(&write, None), []);
    }

    #[test]
    fn compact_json_keeps_strings_and_numbers() {
        let spaced = "{ \"a b\" : [ 1 ,\n 1000000000000000000000000000001 ] ,\t\
                      \"c\":\"x\\\" y\\\\\" }";
        assert_eq!(
            compact_json(spaced),
            "{\"a b\":[1,1000000000000000000000000000001],\"c\":\"x\\\" y\\\\\"}"
        );
    }

    #[test]
    fn mcp_text_must_read_as_args() {
        let cap = Capability::Mcp {
            server: "docs".into(),
            tool: "search".into(),
        };
        let raw = |t: &str| RawValue::from_string(t.into()).unwrap();
        let ok = CapabilityRequest::new(
            cap.clone(),
            Params::Mcp {
                args: json!({"n": 1e30}),
                args_text: raw("{ \"n\" : 1000000000000000000000000000001 }"),
            },
        )
        .unwrap();
        let Params::Mcp { args_text, .. } = ok.params() else {
            panic!()
        };
        assert_eq!(args_text.get(), "{\"n\":1000000000000000000000000000001}");
        for (args, text) in [
            (json!({"n": 2}), "{\"n\":1,\"n\":2}"),
            (json!({"n": 1}), "{\"n\":2}"),
            (json!({"n": 1}), "[1]"),
        ] {
            assert!(CapabilityRequest::new(
                cap.clone(),
                Params::Mcp {
                    args,
                    args_text: raw(text)
                }
            )
            .is_err());
        }
    }
}
