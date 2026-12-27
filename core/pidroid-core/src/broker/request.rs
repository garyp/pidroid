//! Requests (Phase 6 design "Requests", P2, P3, B12): what one use of a resource does, where,
//! and with which arguments.
//!
//! A [`Request`] is `{verb, path, args}`. Its fields are private, so every request went through
//! [`Request::new`] (or a builder that calls it): the path is canonical ([`path::parse`]), the
//! verb fits the path's root, and the arguments are the root's closed set:
//!
//! | Root | Verbs | `args` |
//! |---|---|---|
//! | `fs` | read, write | none |
//! | `net` | read (`GET`, `HEAD`), call (any other method) | `{method, url}` and optionally `always_ask: true` ([`Request::always_ask`]), with which a `call` may also name a permission (`named`, [`super::named`]); `path` = the path of `url`; none on an origin path |
//! | `ext` | call | `{always_ask: true, named}` ([`super::named`]); `path` is `/ext/<named.ext>/<named.key>`, and `/ext` on the wire |
//! | `mcp` | call | the tool call's arguments (any object) |
//! | `model` | call | none |
//! | `ui` | write | none |
//! | `schedules` | write | the schedule's (`label`, `when`, …); a `prompt` makes it an agent run ([`Request::target`]) |
//! | `device` | the op's | the source's declared arguments, `op` included ([`decl::validate_args`]) |
//!
//! Every request keeps the text of its `args` ([`Request::args_text`]): what the card shows and a
//! Once lease pins (B12). For `mcp` it is the source text, compact, with no repeated key and
//! reading as the value (a `tools/call` body's raw `arguments`, or the gate declaration's); for
//! every other root it is the canonical serialization (keys sorted, compact, P3), so the gate's
//! declaration and the host call compare equal. Rust is the only normalizer: a `net` URL is
//! normalized and its method uppercased here, and a request that does not survive validation
//! unchanged is refused where it is decided ([`super::Broker`]'s `evaluate`).

use std::fmt;

use serde_json::value::RawValue;
use serde_json::{Map, Value};

use super::capability::{compact_json, is_identifier, parse_http_url};
use super::named::{self, Named};
use super::path::{self, ResourcePath, Root, Verb};
use super::wire;
use crate::device::decl;
use crate::device::kinds::{self, TextRule};

/// A validated request. Built only by [`Request::new`] and the builders that call it.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    verb: Verb,
    path: ResourcePath,
    args: Map<String, Value>,
    /// The text of `args`: compact; canonical except for `mcp` (module docs).
    args_text: String,
    /// The path grants are matched against ([`Request::target`]).
    target: ResourcePath,
    /// Whether the host call removes what its path names ([`Request::removing`]).
    removes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid request: {0}")]
pub struct RequestError(pub String);

fn bad(msg: impl Into<String>) -> RequestError {
    RequestError(msg.into())
}

/// The argument of a `net` request that marks it [`Request::always_ask`].
const ALWAYS_ASK: &str = "always_ask";

/// The path a request with no resource names a permission on, as the runtime writes it.
const EXT_WIRE_PATH: &str = "/ext";

/// The text of an object no request writes arguments into.
const NO_ARGS: &str = "{}";

/// Limits on a schedule request's text arguments, in characters.
const SCHEDULE_LABEL_MAX: usize = 100;
/// The longest operation name a folder request may carry.
const FOLDER_OP_MAX: usize = 32;
const SCHEDULE_WHEN_MAX: usize = 96;
/// The longest `at` a schedule request may carry: `YYYY-MM-DDTHH:MM`.
const SCHEDULE_AT_MAX: usize = 16;
/// The longest `zone` a schedule request may carry.
const SCHEDULE_ZONE_MAX: usize = 64;
const SCHEDULE_MESSAGE_MAX: usize = 1_000;
const SCHEDULE_PROMPT_MAX: usize = 4_000;

/// A schedule's label is the notification title, so it must pass the `notify` title rules (`card_title`,
/// no title posing as PiDroid) and hold no line break, which a title would turn into a space.
fn schedule_label_checked(label: &str) -> Result<(), RequestError> {
    let rule = TextRule {
        card_title: true,
        ..TextRule::default()
    };
    let plain = kinds::card_title(label).is_some_and(|shown| shown == label);
    if plain && kinds::check_text(label, rule).is_ok() {
        return Ok(());
    }
    Err(bad(
        "a schedule's label is the notification title: no line breaks, control or invisible formatting characters, and it cannot start with \"PiDroid\"",
    ))
}

/// Whether `m` is an HTTP method token (RFC 9110 `token`).
fn is_method_token(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 32
        && m.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

/// `m` with every object's keys in sorted order, whatever order `serde_json` keeps (its `preserve_order` feature is
/// on in any build that links Rolldown, by feature unification): the canonical serialization the module's
/// text rules promise, so the same arguments are the same text in every build.
fn sort_keys(m: Map<String, Value>) -> Map<String, Value> {
    fn sort(v: Value) -> Value {
        match v {
            Value::Object(m) => Value::Object(sort_keys(m)),
            Value::Array(a) => Value::Array(a.into_iter().map(sort).collect()),
            v => v,
        }
    }
    let mut entries: Vec<(String, Value)> = m.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.into_iter().map(|(k, v)| (k, sort(v))).collect()
}

impl Request {
    /// Validates and normalizes a request (the module's table). `args` `None` and `{}` are the
    /// same: no arguments.
    pub fn new(verb: Verb, path: ResourcePath, args: Option<Value>) -> Result<Self, RequestError> {
        let args = match args {
            None => Map::new(),
            Some(Value::Object(m)) => sort_keys(m),
            Some(_) => return Err(bad("args must be an object")),
        };
        match path.root() {
            Root::Fs => Self::fs_checked(verb, path, args),
            Root::Net => Self::net_checked(verb, path, args),
            Root::Mcp => {
                let text = serde_json::to_string(&args).expect("a map serializes");
                Self::mcp_checked(verb, path, args, text)
            }
            Root::Model => Self::plain(verb, path, args, &[Verb::Call]),
            Root::Ui => Self::plain(verb, path, args, &[Verb::Write]),
            Root::Device => Self::device_checked(verb, path, args),
            Root::Schedules => Self::schedule_checked(verb, path, args),
            Root::Ext => Self::ext_checked(verb, path, args),
        }
    }

    /// An `fs` request: no arguments, or a folder request ([`Request::fs_folder`]).
    fn fs_checked(
        verb: Verb,
        path: ResourcePath,
        args: Map<String, Value>,
    ) -> Result<Self, RequestError> {
        if args.is_empty() {
            return Self::plain(verb, path, args, &[Verb::Read, Verb::Write]);
        }
        let folder = args.get("folder") == Some(&Value::Bool(true));
        let op_fits = args.get("op").is_none_or(|op| {
            op.as_str().is_some_and(|op| {
                (1..=FOLDER_OP_MAX).contains(&op.len())
                    && op.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        });
        let keys = args.keys().all(|k| k == "folder" || k == "op");
        if !(folder && op_fits && keys) || path.contents_of().is_some() {
            return Err(bad(format!(
                "{path} takes no arguments but a folder request's folder and op"
            )));
        }
        let args_text = serde_json::to_string(&args).expect("a map serializes");
        let plain = Self::plain(verb, path, Map::new(), &[Verb::Read, Verb::Write])?;
        Ok(Self {
            args,
            args_text,
            removes: false,
            ..plain
        })
    }

    /// A request of a root whose uses take no arguments.
    fn plain(
        verb: Verb,
        path: ResourcePath,
        args: Map<String, Value>,
        verbs: &[Verb],
    ) -> Result<Self, RequestError> {
        if !verbs.contains(&verb) {
            return Err(bad(format!("{verb} does not apply to {path}")));
        }
        if let Some(k) = args.keys().next() {
            return Err(bad(format!(
                "{path} takes no arguments, not {:?}",
                k.chars().take(64).collect::<String>()
            )));
        }
        Ok(Self {
            verb,
            target: path.clone(),
            path,
            args,
            args_text: NO_ARGS.into(),
            removes: false,
        })
    }

    fn net_checked(
        verb: Verb,
        path: ResourcePath,
        args: Map<String, Value>,
    ) -> Result<Self, RequestError> {
        if verb == Verb::Write {
            return Err(bad(format!("write does not apply to {path}")));
        }
        if args.is_empty() {
            // Origin scope: decided for the whole origin, as `request_grant` asks for it.
            if path.family_root() != path {
                return Err(bad(format!(
                    "{path} is not an origin path: a page request gives its method and url"
                )));
            }
            return Self::plain(verb, path, args, &[Verb::Read, Verb::Call]);
        }
        if let Some(k) = args
            .keys()
            .find(|k| !matches!(k.as_str(), "method" | "url" | ALWAYS_ASK | named::ARG))
        {
            return Err(bad(format!(
                "a net request's args are method, url, always_ask and named, not {:?}",
                k.chars().take(64).collect::<String>()
            )));
        }
        let text = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| bad(format!("a net request's {k} must be a string")))
        };
        let method = text("method")?;
        if !is_method_token(method) {
            return Err(bad(format!(
                "bad HTTP method {:?}",
                method.chars().take(32).collect::<String>()
            )));
        }
        // Methods are classified case-insensitively: `get` reads.
        let method = method.to_ascii_uppercase();
        let url = parse_http_url("url", text("url")?).map_err(|e| bad(e.0))?;
        let page = path::net(&url).map_err(|e| bad(e.0))?;
        if page != path {
            return Err(bad(format!("{path} is not the path of {url}")));
        }
        let want = Verb::for_method(&method);
        if want != verb {
            return Err(bad(format!("{method} is {want}, not {verb}")));
        }
        let always_ask = match args.get(ALWAYS_ASK) {
            None => false,
            Some(Value::Bool(true)) => true,
            Some(_) => return Err(bad("a net request's always_ask can only be true")),
        };
        let named = match args.get(named::ARG) {
            None => None,
            Some(_) if !always_ask || verb != Verb::Call => {
                return Err(bad("only an always_ask call request names a permission"))
            }
            Some(v) => Some(Named::from_stored(v)?),
        };
        let mut args = Map::new();
        if always_ask {
            args.insert(ALWAYS_ASK.into(), Value::Bool(true));
        }
        args.insert("method".into(), Value::String(method));
        if let Some(named) = named {
            args.insert(named::ARG.into(), named.to_value());
        }
        args.insert("url".into(), Value::String(url.to_string()));
        let args = sort_keys(args);
        let args_text = serde_json::to_string(&args).expect("a map serializes");
        Ok(Self {
            verb,
            target: path.clone(),
            path,
            args,
            args_text,
            removes: false,
        })
    }

    /// A request with no resource, for a permission an extension names.
    fn ext_checked(
        verb: Verb,
        path: ResourcePath,
        args: Map<String, Value>,
    ) -> Result<Self, RequestError> {
        if verb != Verb::Call {
            return Err(bad(format!("{verb} does not apply to {path}")));
        }
        if args.len() != 2 || args.get(ALWAYS_ASK) != Some(&Value::Bool(true)) {
            return Err(bad(format!("{path} takes always_ask: true and named")));
        }
        let named = Named::from_stored(
            args.get(named::ARG)
                .ok_or_else(|| bad(format!("{path} takes always_ask: true and named")))?,
        )?;
        if path::ext(&named.ext, &named.key).map_err(|e| bad(e.0))? != path {
            return Err(bad(format!("{path} is not the path of its permission")));
        }
        let mut stored = Map::new();
        stored.insert(ALWAYS_ASK.into(), Value::Bool(true));
        stored.insert(named::ARG.into(), named.to_value());
        let args = sort_keys(stored);
        let args_text = serde_json::to_string(&args).expect("a map serializes");
        Ok(Self {
            verb,
            target: path.clone(),
            path,
            args,
            args_text,
            removes: false,
        })
    }

    /// An `mcp` request whose arguments `args` have the source text `text` (any spacing).
    fn mcp_checked(
        verb: Verb,
        path: ResourcePath,
        args: Map<String, Value>,
        text: String,
    ) -> Result<Self, RequestError> {
        if verb != Verb::Call {
            return Err(bad(format!("{verb} does not apply to {path}")));
        }
        // The card shows the text: it must read one way only, and as `args`.
        let compact = compact_json(&text);
        let value = Value::Object(args);
        if crate::egress::mcp::parse_unique(compact.as_bytes()).as_ref() != Some(&value) {
            return Err(bad(format!(
                "{path} arguments repeat a key or do not match their text"
            )));
        }
        let Value::Object(args) = value else {
            unreachable!("built as an object")
        };
        Ok(Self {
            verb,
            target: path.clone(),
            path,
            args,
            args_text: compact,
            removes: false,
        })
    }

    /// A `schedules` request: `write` with the schedule's arguments, each checked for the card.
    fn schedule_checked(
        verb: Verb,
        path: ResourcePath,
        args: Map<String, Value>,
    ) -> Result<Self, RequestError> {
        if verb != Verb::Write {
            return Err(bad(format!("{verb} does not apply to {path}")));
        }
        for (k, v) in &args {
            let shown = || k.chars().take(64).collect::<String>();
            match (k.as_str(), v) {
                ("report", Value::Bool(_)) => {}
                ("report", _) => return Err(bad("a schedule's report must be a boolean")),
                ("start", Value::String(s)) => {
                    if !matches!(s.as_str(), "due" | "on_open") {
                        return Err(bad("a schedule's start is due or on_open"));
                    }
                }
                ("label" | "when" | "message" | "prompt", Value::String(s)) => {
                    let max = match k.as_str() {
                        "label" => SCHEDULE_LABEL_MAX,
                        "when" => SCHEDULE_WHEN_MAX,
                        "message" => SCHEDULE_MESSAGE_MAX,
                        _ => SCHEDULE_PROMPT_MAX,
                    };
                    let n = s.chars().count();
                    if !(1..=max).contains(&n) {
                        return Err(bad(format!(
                            "a schedule's {k} must be 1 to {max} characters"
                        )));
                    }
                    if k == "label" {
                        schedule_label_checked(s)?;
                    }
                }
                ("zone", Value::String(s)) => {
                    // The card shows the zone, so a name the tz database does not know is no request.
                    if s.chars().count() > SCHEDULE_ZONE_MAX || jiff::tz::db().get(s).is_err() {
                        return Err(bad(
                            "a schedule's zone must be an IANA time zone name such as America/New_York",
                        ));
                    }
                }
                ("at", Value::String(s)) => {
                    if s.chars().count() > SCHEDULE_AT_MAX || crate::zone::parse_local(s).is_err() {
                        return Err(bad(
                            "a schedule's at must be a local time YYYY-MM-DDTHH:MM on a date that exists",
                        ));
                    }
                }
                ("label" | "when" | "message" | "prompt" | "start" | "zone" | "at", _) => {
                    return Err(bad(format!("a schedule's {k} must be a string")));
                }
                _ => {
                    return Err(bad(format!(
                        "a schedule request takes label, when, at, message, prompt, start, report and zone, not {:?}",
                        shown()
                    )))
                }
            }
        }
        for required in ["label", "when"] {
            if !args.contains_key(required) {
                return Err(bad(format!("a schedule request needs a {required}")));
            }
        }
        // The arguments, not the caller, say whether the agent runs: a request is made on the
        // conversation's path, and one with a prompt is granted on its run path.
        if path != path.family_root() {
            return Err(bad(format!(
                "a schedule is requested on {}",
                path.family_root()
            )));
        }
        let target = match args.contains_key("prompt") {
            true => {
                let conversation = path.as_str().trim_start_matches("/schedules/");
                path::schedule_runs(conversation).map_err(|e| bad(e.0))?
            }
            false => path.clone(),
        };
        let args_text = serde_json::to_string(&args).expect("a map serializes");
        Ok(Self {
            verb,
            target,
            path,
            args,
            args_text,
            removes: false,
        })
    }

    fn device_checked(
        verb: Verb,
        path: ResourcePath,
        args: Map<String, Value>,
    ) -> Result<Self, RequestError> {
        let src = decl::sources()
            .get(path.as_str())
            .ok_or_else(|| bad(format!("{path} is not a device source")))?;
        let value = Value::Object(args);
        let (name, op) = decl::validate_args(src, &value).map_err(|e| bad(e.message))?;
        if op.verb != verb {
            return Err(bad(format!("{path} op {name} is {}, not {verb}", op.verb)));
        }
        let target = decl::templated_path(src, op, &value)
            .map_err(bad)?
            .unwrap_or_else(|| path.clone());
        let args_text = serde_json::to_string(&value).expect("a value serializes");
        let Value::Object(args) = value else {
            unreachable!("built as an object")
        };
        Ok(Self {
            verb,
            path,
            args,
            args_text,
            target,
            removes: false,
        })
    }

    /// `call /mcp/<server>/<tool>` with arguments whose source text is `args_text` (a
    /// `tools/call` body's raw `arguments`): kept compact, as written (W3 C4).
    pub fn mcp(server: &str, tool: &str, args_text: &RawValue) -> Result<Self, RequestError> {
        let path = path::mcp(server, tool).map_err(|e| bad(e.0))?;
        let compact = compact_json(args_text.get());
        let args = match crate::egress::mcp::parse_unique(compact.as_bytes()) {
            Some(Value::Object(m)) => m,
            Some(_) => return Err(bad(format!("{path} arguments must be an object"))),
            None => {
                return Err(bad(format!(
                    "{path} arguments repeat a key or are not JSON"
                )))
            }
        };
        Self::mcp_checked(Verb::Call, path, args, compact)
    }

    /// `<verb> /fs/<vfs>`: `vfs` normalized, inside a mount.
    pub fn fs(verb: Verb, vfs: &str) -> Result<Self, RequestError> {
        let path = path::fs(vfs).map_err(|e| bad(e.0))?;
        Self::new(verb, path, None)
    }

    /// `<verb>` on the files in the folder `vfs` and below, for operation `op`: what a tool
    /// that writes many of them declares, so one card asks for all of them
    /// ([`path::Match::Files`]). It covers creating and changing, never removing.
    pub fn fs_folder(verb: Verb, vfs: &str, op: Option<&str>) -> Result<Self, RequestError> {
        let path = path::fs(vfs).map_err(|e| bad(e.0))?;
        let mut args = Map::new();
        args.insert("folder".into(), Value::Bool(true));
        if let Some(op) = op {
            args.insert("op".into(), Value::String(op.to_owned()));
        }
        Self::new(verb, path, Some(Value::Object(args)))
    }

    /// Whether this is a folder request ([`Request::fs_folder`]).
    pub fn is_folder(&self) -> bool {
        self.path.root() == Root::Fs && !self.args.is_empty()
    }

    /// This request, for a host call that removes what its path names: a grant on the files
    /// in a folder does not cover it. Not part of the stored form, so the card and its answer
    /// are those of the plain request.
    pub fn removing(mut self) -> Self {
        self.removes = true;
        self
    }

    pub fn removes(&self) -> bool {
        self.removes
    }

    /// `<verb>` on what the folder `vfs` holds ([`path::fs_contents`]).
    pub fn fs_contents(verb: Verb, vfs: &str) -> Result<Self, RequestError> {
        let path = path::fs_contents(vfs).map_err(|e| bad(e.0))?;
        Self::new(verb, path, None)
    }

    /// The page request `method url`: `read` for `GET`/`HEAD`, else `call`, on the path of `url`.
    pub fn net(method: &str, url: &str) -> Result<Self, RequestError> {
        let upper = method.to_ascii_uppercase();
        let parsed = parse_http_url("url", url).map_err(|e| bad(e.0))?;
        let path = path::net(&parsed).map_err(|e| bad(e.0))?;
        let mut args = Map::new();
        args.insert("method".into(), Value::String(method.to_owned()));
        args.insert("url".into(), Value::String(url.to_owned()));
        Self::new(Verb::for_method(&upper), path, Some(Value::Object(args)))
    }

    /// `<verb>` on the origin path of `origin` (canonical, `scheme://host[:port]`): a request
    /// decided for the whole origin.
    pub fn net_origin(verb: Verb, origin: &str) -> Result<Self, RequestError> {
        let url = parse_http_url("origin", &format!("{origin}/")).map_err(|e| bad(e.0))?;
        if url.origin().ascii_serialization() != origin {
            return Err(bad(format!("{origin:?} is not a canonical origin")));
        }
        let path = path::net_origin(&url).map_err(|e| bad(e.0))?;
        Self::new(verb, path, None)
    }

    /// `call /model/<provider>`.
    pub fn model(provider: &str) -> Result<Self, RequestError> {
        if !is_identifier(provider) {
            return Err(bad(format!("bad model provider {provider:?}")));
        }
        Self::new(
            Verb::Call,
            path::model(provider).map_err(|e| bad(e.0))?,
            None,
        )
    }

    /// `write /schedules/<conversation_id>` with a schedule's arguments (`label`, `when`, and
    /// optionally `at`, `message`, `prompt`, `start`, `report`, `zone`).
    pub fn schedule(conversation_id: &str, args: Value) -> Result<Self, RequestError> {
        let path = path::schedules(conversation_id).map_err(|e| bad(e.0))?;
        Self::new(Verb::Write, path, Some(args))
    }

    /// `write /ui/surfaces`.
    pub fn surface() -> Self {
        Self::new(Verb::Write, path::surfaces(), None).expect("write /ui/surfaces is valid")
    }

    /// A request on device source `source` (its root, `/device/<name>`) with `args` (`op`
    /// included); the verb is the op's. The arguments are validated once, by
    /// [`Request::new`] (an unknown or missing op is refused there).
    pub fn device(source: &str, args: Value) -> Result<Self, RequestError> {
        let path = path::parse(source).map_err(|e| bad(e.0))?;
        let src = decl::sources()
            .get(path.as_str())
            .ok_or_else(|| bad(format!("{path} is not a device source")))?;
        let verb = args
            .get("op")
            .and_then(Value::as_str)
            .and_then(|name| src.ops.get(name))
            .map_or(Verb::Call, |op| op.verb);
        Self::new(verb, path, Some(args))
    }

    pub fn verb(&self) -> Verb {
        self.verb
    }

    pub fn path(&self) -> &ResourcePath {
        &self.path
    }

    /// The path grants are matched against: [`Request::path`], a templated device op's
    /// filled path (`/device/open/https/com.example/`), or the run path of a schedule with a
    /// prompt ([`path::schedule_runs`]).
    pub fn target(&self) -> &ResourcePath {
        &self.target
    }

    pub fn args(&self) -> &Map<String, Value> {
        &self.args
    }

    /// The text of [`Request::args`] (module docs): `{}` when there are none.
    pub fn args_text(&self) -> &str {
        &self.args_text
    }

    /// Whether the request asks on its own card: no grant made for other requests allows it,
    /// only the lease its card's answer minted or a lasting grant of its kind
    /// ([`GrantKind`](super::GrantKind)) that such an answer made. For an action a broader
    /// grant was never meant to reach. Untrusted code may set it, so a card never says which
    /// tool or what content a lasting grant of its kind is limited to: a call that such a grant
    /// lets run may also make the plain request of the same method and URL.
    pub fn always_ask(&self) -> bool {
        matches!(self.path.root(), Root::Net | Root::Ext) && self.args.contains_key(ALWAYS_ASK)
    }

    /// The permission an extension names with this request.
    pub fn named(&self) -> Option<Named> {
        matches!(self.path.root(), Root::Net | Root::Ext)
            .then(|| self.args.get(named::ARG))
            .flatten()
            .and_then(|v| Named::from_stored(v).ok())
    }

    /// Whether a lease pinned to the arguments `pin` ([`Request::args_text`]) covers this
    /// request: its own text, or, when `pin` is marked [`Request::always_ask`] and this
    /// request is not, the same method and URL. The latter is the plain request the marked
    /// call then makes under its lease.
    pub(crate) fn covered_by_pin(&self, pin: &str) -> bool {
        if pin == self.args_text {
            return true;
        }
        if self.path.root() != Root::Net || self.always_ask() || self.url().is_none() {
            return false;
        }
        serde_json::from_str::<Map<String, Value>>(pin).is_ok_and(|pin| {
            pin.contains_key(ALWAYS_ASK)
                && ["method", "url"]
                    .iter()
                    .all(|k| pin.get(*k) == self.args.get(*k))
        })
    }

    /// A `net` page request's method (uppercase).
    pub fn method(&self) -> Option<&str> {
        self.net_arg("method")
    }

    /// A `net` page request's URL (normalized; the query included).
    pub fn url(&self) -> Option<&str> {
        self.net_arg("url")
    }

    fn net_arg(&self, key: &str) -> Option<&str> {
        (self.path.root() == Root::Net)
            .then(|| self.args.get(key).and_then(Value::as_str))
            .flatten()
    }

    /// The stored form (grants' pins, approvals, notices): `{"verb", "path", "args"}`, `args`
    /// the [`Request::args_text`] as a JSON string, keys sorted. Two requests store the same
    /// text exactly when they are equal.
    pub(crate) fn to_json(&self) -> String {
        serde_json::json!({
            "verb": self.verb.as_str(),
            "path": self.path.as_str(),
            "args": self.args_text,
        })
        .to_string()
    }

    /// A request from its stored form ([`Request::to_json`]), validated again.
    pub(crate) fn from_json(s: &str) -> Result<Self, RequestError> {
        let v: Value =
            serde_json::from_str(s).map_err(|e| bad(format!("bad request JSON: {e}")))?;
        let field = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| bad(format!("stored request has no {k}")))
        };
        let verb = Verb::parse(field("verb")?).ok_or_else(|| bad("stored request's verb"))?;
        let path = path::parse(field("path")?).map_err(|e| bad(e.0))?;
        let text = field("args")?;
        let req = Self::from_parts(verb, path, text)?;
        if req.args_text != text {
            return Err(bad("stored request's args are not in stored form"));
        }
        Ok(req)
    }

    /// A request from its verb, path and the source text of its arguments: an `mcp` request
    /// keeps the text; every other root reads the value.
    fn from_parts(verb: Verb, path: ResourcePath, text: &str) -> Result<Self, RequestError> {
        let args = match crate::egress::mcp::parse_unique(compact_json(text).as_bytes()) {
            Some(Value::Object(m)) => m,
            _ => return Err(bad("args must be an object with no repeated key")),
        };
        if path.root() == Root::Mcp {
            return Self::mcp_checked(verb, path, args, text.to_owned());
        }
        Self::new(verb, path, Some(Value::Object(args)))
    }

    /// A request from its wire JSON text `text` (the gate's declaration, as the runtime wrote
    /// it), asked by a tool of extension `ext` (`None` when no extension is known to own it),
    /// as [`Request::from_wire`] converts it, except that an `mcp` request's text is the
    /// declaration's raw `args` (`{}` when absent), so its card shows them as written.
    pub(crate) fn from_wire_text(text: &str, ext: Option<&str>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        struct RawArgs {
            args: Option<Box<RawValue>>,
        }
        let w: wire::Request = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if w.path.as_str() != EXT_WIRE_PATH {
            let path = path::parse(&w.path).map_err(|e| e.to_string())?;
            if path.root() == Root::Mcp {
                let raw: RawArgs = serde_json::from_str(text).map_err(|e| e.to_string())?;
                let raw = raw.args.as_ref().map_or(NO_ARGS, |t| t.get());
                return Self::from_parts(verb_of(w.verb), path, raw).map_err(|e| e.to_string());
            }
        }
        Self::from_wire(w, ext).map_err(|e| e.to_string())
    }

    /// The wire shape (the schema's `Request`): the path parsed canonical, then
    /// [`Request::new`]. A named permission takes its extension from `ext`, and `/ext`, the
    /// wire path of one with no resource, becomes `/ext/<extension>/<key>`; no path below
    /// `/ext` is taken from the wire.
    fn from_wire(w: wire::Request, ext: Option<&str>) -> Result<Self, RequestError> {
        let verb = verb_of(w.verb);
        let mut args = Some(Value::Object(w.args));
        let permission = |args: &Option<Value>| -> Result<Option<Named>, RequestError> {
            args.as_ref()
                .and_then(|a| a.get(named::ARG))
                .map(|v| Named::from_wire(v, ext))
                .transpose()
        };
        let (path, named) = if w.path.as_str() == EXT_WIRE_PATH {
            let named = permission(&args)?
                .ok_or_else(|| bad(format!("{EXT_WIRE_PATH} takes a named permission")))?;
            let path = path::ext(&named.ext, &named.key).map_err(|e| bad(e.0))?;
            (path, Some(named))
        } else {
            let path = path::parse(&w.path).map_err(|e| bad(e.0))?;
            match path.root() {
                Root::Ext => {
                    return Err(bad(format!("a permission is asked for on {EXT_WIRE_PATH}")))
                }
                Root::Net => {
                    let named = permission(&args)?;
                    (path, named)
                }
                _ => (path, None),
            }
        };
        if let (Some(named), Some(Value::Object(m))) = (named, args.as_mut()) {
            m.insert(named::ARG.into(), named.to_value());
        }
        Self::new(verb, path, args)
    }
}

fn verb_of(v: wire::Verb) -> Verb {
    match v {
        wire::Verb::Read => Verb::Read,
        wire::Verb::Write => Verb::Write,
        wire::Verb::Call => Verb::Call,
    }
}

impl TryFrom<wire::Request> for Request {
    type Error = RequestError;

    /// [`Request::from_wire`] for no extension's tool, so it names no permission.
    fn try_from(w: wire::Request) -> Result<Self, Self::Error> {
        Self::from_wire(w, None)
    }
}

/// `<verb> <target>`: how refusals, notices and audit rows name a request (P13). A `net`
/// request's path never holds its query.
impl fmt::Display for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.verb, self.target)
    }
}
