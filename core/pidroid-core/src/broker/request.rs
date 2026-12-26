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
//! | `net` | read (`GET`, `HEAD`), call (any other method) | `{method, url}` and optionally `always_ask: true` ([`Request::always_ask`]), with which a `call` may also name `pages` ([`Request::pages`]), or `opens_pages: true` ([`Request::opens_pages`]), or what a git push does (`push`, [`Request::push`]); `path` = the path of `url`; none on an origin path |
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

/// The argument of a marked `net` `call` that names the pages the call says it reads.
const PAGES: &str = "pages";

/// The argument of a marked `net` `call` that says the service it reaches may open web pages
/// of its own choosing.
const OPENS_PAGES: &str = "opens_pages";

/// The argument of a marked `net` request that says, in the tool's words, what a lasting allow
/// of it covers.
const COVERS: &str = "covers";

/// The argument of a marked `net` `POST` that names the refs a git push deletes or overwrites.
const PUSH: &str = "push";

/// What a git push request's address adds to the repository's: nothing is sent there, it is
/// where the permission for such pushes is kept.
const FORCE_PUSH: &str = "/force-push";

/// Most refs one git push request may name.
pub(crate) const MAX_PUSH_REFS: usize = 20;

/// Longest name of a ref in a git push request, in characters.
const MAX_REF_CHARS: usize = 300;

/// Longest [`Request::covers`], in characters.
const MAX_COVERS_CHARS: usize = 200;

/// Most pages one request may name.
const MAX_PAGES: usize = 20;

/// What a git push does to a ref that cannot be taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefOp {
    /// Removes it.
    Delete,
    /// Moves it somewhere that may leave out what it held.
    Force,
}

impl RefOp {
    fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Force => "force",
        }
    }
}

/// One ref a git push deletes or overwrites ([`Request::push`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RefChange {
    /// Its full name (`refs/heads/main`).
    pub name: String,
    pub op: RefOp,
}

/// Whether `name` is a full ref name git takes (git-check-ref-format, its character rules)
/// that a card can show.
fn is_ref_name(name: &str) -> bool {
    name.strip_prefix("refs/").is_some_and(|r| !r.is_empty())
        && name.chars().count() <= MAX_REF_CHARS
        && !name.chars().any(|c| {
            c.is_whitespace()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
                || super::capability::card_unsafe(c)
        })
}

/// The `push` argument `v`, in name order.
fn push_checked(v: &Value) -> Result<Vec<RefChange>, RequestError> {
    let list = v
        .as_array()
        .filter(|a| (1..=MAX_PUSH_REFS).contains(&a.len()))
        .ok_or_else(|| bad(format!("a git push names 1 to {MAX_PUSH_REFS} refs")))?;
    let mut out = list
        .iter()
        .map(|c| {
            let c = c
                .as_object()
                .filter(|c| c.len() == 2)
                .ok_or_else(|| bad("a git push's change is an op and a ref"))?;
            let op = match c.get("op").and_then(Value::as_str) {
                Some("delete") => RefOp::Delete,
                Some("force") => RefOp::Force,
                _ => return Err(bad("a git push's op is delete or force")),
            };
            let name = c
                .get("ref")
                .and_then(Value::as_str)
                .filter(|n| is_ref_name(n))
                .ok_or_else(|| bad("a git push's ref is not a full ref name a card can show"))?;
            Ok(RefChange {
                name: name.to_owned(),
                op,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    out.sort();
    if out.windows(2).any(|w| w[0].name == w[1].name) {
        return Err(bad("a git push names a ref twice"));
    }
    Ok(out)
}

fn push_value(changes: &[RefChange]) -> Value {
    changes
        .iter()
        .map(|c| serde_json::json!({"op": c.op.as_str(), "ref": c.name}))
        .collect()
}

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

/// The `pages` argument `v`: 1 to [`MAX_PAGES`] `http(s)` URLs, normalized.
fn pages_checked(v: &Value) -> Result<Vec<Value>, RequestError> {
    let list = v
        .as_array()
        .filter(|a| (1..=MAX_PAGES).contains(&a.len()))
        .ok_or_else(|| bad(format!("a request's pages are 1 to {MAX_PAGES} URLs")))?;
    list.iter()
        .map(|p| {
            let s = p.as_str().ok_or_else(|| bad("a page must be a string"))?;
            let url = parse_http_url("page", s).map_err(|e| bad(e.0))?;
            Ok(Value::String(url.to_string()))
        })
        .collect()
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
        if let Some(k) = args.keys().find(|k| {
            !matches!(
                k.as_str(),
                "method" | "url" | ALWAYS_ASK | PAGES | OPENS_PAGES | COVERS | PUSH
            )
        }) {
            return Err(bad(format!(
                "a net request's args are method, url, always_ask, pages, opens_pages, covers and \
                 push, not {:?}",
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
        let pages = match args.get(PAGES) {
            None => None,
            Some(_) if !always_ask || verb != Verb::Call => {
                return Err(bad("only an always_ask call request names pages"))
            }
            Some(v) => Some(pages_checked(v)?),
        };
        let opens_pages = match args.get(OPENS_PAGES) {
            None => false,
            Some(_) if !always_ask || verb != Verb::Call || pages.is_some() => {
                return Err(bad(
                    "only an always_ask call request that names no pages says opens_pages",
                ))
            }
            Some(Value::Bool(true)) => true,
            Some(_) => return Err(bad("a net request's opens_pages can only be true")),
        };
        let covers = match args.get(COVERS) {
            None => None,
            Some(_) if !always_ask => return Err(bad("only an always_ask request says covers")),
            Some(v) => Some(
                v.as_str()
                    .filter(|s| {
                        (1..=MAX_COVERS_CHARS).contains(&s.chars().count())
                            && !s.chars().any(super::capability::card_unsafe)
                    })
                    .ok_or_else(|| {
                        bad(format!(
                            "a request's covers is 1 to {MAX_COVERS_CHARS} characters with no \
                             control or format character"
                        ))
                    })?,
            ),
        };
        let push = match args.get(PUSH) {
            None => None,
            Some(_) if !always_ask || method != "POST" => {
                return Err(bad("only an always_ask POST request names a git push"))
            }
            Some(_) if pages.is_some() || opens_pages || covers.is_some() => {
                return Err(bad(
                    "a git push request names no pages, no opens_pages and no covers",
                ))
            }
            Some(_) if !url.path().ends_with(FORCE_PUSH) || url.query().is_some() => {
                return Err(bad(format!(
                    "a git push request's url is the repository's with {FORCE_PUSH} added"
                )))
            }
            Some(v) => Some(push_checked(v)?),
        };
        // In key order, as the canonical text has them.
        let mut args = Map::new();
        if always_ask {
            args.insert(ALWAYS_ASK.into(), Value::Bool(true));
        }
        if let Some(covers) = covers {
            args.insert(COVERS.into(), Value::String(covers.to_owned()));
        }
        args.insert("method".into(), Value::String(method));
        if opens_pages {
            args.insert(OPENS_PAGES.into(), Value::Bool(true));
        }
        if let Some(pages) = pages {
            args.insert(PAGES.into(), Value::Array(pages));
        }
        if let Some(push) = push {
            args.insert(PUSH.into(), push_value(&push));
        }
        args.insert("url".into(), Value::String(url.to_string()));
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

    /// What a git push to the repository at `repo` (its query is left out) needs the user's
    /// answer for: `changes`, each ref it deletes or overwrites. Always asked about, at the
    /// repository's address with `/force-push` added.
    pub fn git_push(repo: &url::Url, changes: &[RefChange]) -> Result<Self, RequestError> {
        let mut url = repo.clone();
        url.set_query(None);
        url.set_fragment(None);
        url.set_path(&format!(
            "{}{FORCE_PUSH}",
            repo.path().trim_end_matches('/')
        ));
        let path = path::net(&url).map_err(|e| bad(e.0))?;
        let args = serde_json::json!({
            "method": "POST", "url": url.as_str(), ALWAYS_ASK: true, PUSH: push_value(changes),
        });
        Self::new(Verb::Call, path, Some(args))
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
        self.path.root() == Root::Net && self.args.contains_key(ALWAYS_ASK)
    }

    /// What the tool says a lasting allow of this marked `net` request covers; nothing checks
    /// it.
    pub fn covers(&self) -> Option<&str> {
        self.net_arg(COVERS)
    }

    /// Whether a marked `net` `call` says the service it reaches may open web pages of its own
    /// choosing. The card says so as the tool's statement: nothing checks the request's body.
    pub fn opens_pages(&self) -> bool {
        self.path.root() == Root::Net && self.args.contains_key(OPENS_PAGES)
    }

    /// The addresses of the pages a marked `net` `call` says it reads through its URL
    /// (normalized, in call order); empty for every other request. The card lists them as the
    /// tool's statement: nothing checks what the request's body asks for.
    pub fn pages(&self) -> Vec<&str> {
        if self.path.root() != Root::Net {
            return Vec::new();
        }
        self.args
            .get(PAGES)
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |a| a.iter().filter_map(Value::as_str).collect())
    }

    /// The refs a git push deletes or overwrites ([`Request::git_push`]), in name order; empty
    /// for every other request. Egress asks for exactly these before it sends such a push, so
    /// an answer covers no other change.
    pub fn push(&self) -> Vec<RefChange> {
        if self.path.root() != Root::Net {
            return Vec::new();
        }
        self.args
            .get(PUSH)
            .and_then(|v| push_checked(v).ok())
            .unwrap_or_default()
    }

    /// The address of the repository whose destructive pushes a lasting allow of this request
    /// would cover: any marked request at a repository's `/force-push` that names no pages
    /// and opens none, whether or not it says what it pushes.
    pub fn force_push_repo(&self) -> Option<&str> {
        self.url()
            .filter(|_| self.always_ask() && self.pages().is_empty() && !self.opens_pages())?
            .strip_suffix(FORCE_PUSH)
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
    /// it), as [`TryFrom`] converts it, except that an `mcp` request's text is the
    /// declaration's raw `args` (`{}` when absent), so its card shows them as written.
    pub(crate) fn from_wire_text(text: &str) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        struct RawArgs {
            args: Option<Box<RawValue>>,
        }
        let w: wire::Request = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let path = path::parse(&w.path).map_err(|e| e.to_string())?;
        if path.root() != Root::Mcp {
            return Self::try_from(w).map_err(|e| e.to_string());
        }
        let raw: RawArgs = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let raw = raw.args.as_ref().map_or(NO_ARGS, |t| t.get());
        Self::from_parts(verb_of(w.verb), path, raw).map_err(|e| e.to_string())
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

    /// The wire shape (the schema's `Request`): the path parsed canonical, then
    /// [`Request::new`].
    fn try_from(w: wire::Request) -> Result<Self, Self::Error> {
        let path = path::parse(&w.path).map_err(|e| bad(e.0))?;
        Self::new(verb_of(w.verb), path, Some(Value::Object(w.args)))
    }
}

/// `<verb> <target>`: how refusals, notices and audit rows name a request (P13). A `net`
/// request's path never holds its query.
impl fmt::Display for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.verb, self.target)
    }
}
