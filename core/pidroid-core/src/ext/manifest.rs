//! An extension's `package.json` (spec §7.7; plan 2a "Extension rules" and "Capability
//! declarations"): its shape only. [`Snapshot::manifest`](super::Snapshot::manifest) also
//! checks that the entries and the test are files of the extension.
//!
//! The `pidroid` key:
//!
//! ```json
//! "pidroid": {
//!   "extensions": ["./index.ts"],
//!   "test": "./test.ts",
//!   "capabilities": { "<tool>": [ <request template>, … ] },
//!   "toolViews": { "<tool>": { "displayName": …, "icon": …, "summary": … } }
//! }
//! ```
//!
//! A request template is a `CapabilityRequest` (`core/schema/capabilities.schema.json`) in which
//! a string field may be exactly `"{args.<key>}"`, filled from the call's arguments by the
//! runtime (`fillRequests`) before `broker_check` validates the full request. Placeholders are
//! refused in `kind`, `mount` and `op`, and inside a device request's `args` only top-level
//! values may be one. `fs` may omit `mount` (derived from `path`) and `net` may omit `origin`
//! (derived from `url`). Every literal field is validated here, with
//! [`crate::broker::capability`]'s rules.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::snapshot::{check_path, snapshot_key};
use crate::broker::capability::{
    is_identifier, normalize_origin, parse_http_url, Capability, CapabilityRequest, DeviceOp, FsOp,
    Mount, Params,
};

/// Most entries in `pidroid.extensions`.
pub const MAX_ENTRIES: usize = 8;

/// A validated `package.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    /// `pidroid.extensions`, as written (`./index.ts`).
    pub entries: Vec<String>,
    /// `pidroid.test`, as written.
    pub test: String,
    /// `pidroid.capabilities`: each tool's request templates, validated.
    pub capabilities: BTreeMap<String, Vec<Value>>,
    /// `pidroid.toolViews` (`{}` when absent): each view checked by
    /// [`crate::a2ui::check_tool_view`].
    pub tool_views: Value,
    /// `pi.skills` as written (plan 2d Task 7), `Some` when `pi` lists any resource
    /// (`extensions`, `skills`, `prompts` or `themes`: upstream pi-coding-agent 1.8.0
    /// `hasManifestResourceFields`, `dist/core/package-manager.js` L490–492), so the package's
    /// skills are then exactly the ones `pi.skills` names (none when it is absent); `None`: the
    /// conventional `skills/` directory ([`crate::ext::skills::extension_skills`]).
    pub pi_skills: Option<Vec<String>>,
}

/// The keys `pidroid` may have.
const PIDROID_KEYS: [&str; 4] = ["extensions", "test", "capabilities", "toolViews"];

/// Parses and checks `package.json`. The error starts with the field it is about
/// (`version: …`, `pidroid.capabilities.fetch[0].mount: …`).
pub fn parse_manifest(package_json: &[u8]) -> Result<Manifest, String> {
    let v: Value =
        serde_json::from_slice(package_json).map_err(|e| format!("package.json: {e}"))?;
    let Value::Object(top) = v else {
        return Err("package.json: not a JSON object".into());
    };
    let name = string(&top, "name", "name")?.ok_or("name: missing")?;
    if !is_name(name) {
        return Err(format!(
            "name: {name:?} is not 1-64 characters of lowercase letters, digits and hyphens"
        ));
    }
    if super::is_reserved_name(name) {
        return Err(format!(
            "name: {name:?} is the name of a built-in or reserved extension"
        ));
    }
    let version = string(&top, "version", "version")?.ok_or("version: missing")?;
    if !is_version(version) {
        return Err(format!(
            "version: {version:?} is not 1-32 characters of [0-9A-Za-z.+-], starting with a \
             letter or digit and not ending .tmp"
        ));
    }
    let description = string(&top, "description", "description")?.map(str::to_owned);
    if top
        .get("pi")
        .is_some_and(|pi| pi.get("extensions").is_some())
    {
        return Err(
            "pi.extensions: PiDroid does not read it; list the entries in pidroid.extensions"
                .into(),
        );
    }
    let pi_skills = pi_resources(top.get("pi"))?.skills;
    let Some(Value::Object(pidroid)) = top.get("pidroid") else {
        return Err("pidroid: missing or not an object".into());
    };
    if let Some(k) = pidroid.keys().find(|k| !PIDROID_KEYS.contains(&k.as_str())) {
        return Err(format!(
            "pidroid.{k}: unknown key (allowed: {})",
            PIDROID_KEYS.join(", ")
        ));
    }
    let entries = entries(pidroid.get("extensions"))?;
    let test = string(pidroid, "test", "pidroid.test")?.ok_or("pidroid.test: missing")?;
    relative_path("pidroid.test", test)?;
    let capabilities = match pidroid.get("capabilities") {
        None => BTreeMap::new(),
        Some(c) => capabilities(c)?,
    };
    let tool_views = match pidroid.get("toolViews") {
        None => Value::Object(Map::new()),
        Some(v) => tool_views(v)?,
    };
    Ok(Manifest {
        name: name.to_owned(),
        version: version.to_owned(),
        description,
        entries,
        test: test.to_owned(),
        capabilities,
        tool_views,
        pi_skills,
    })
}

/// The resource keys of upstream's `pi` manifest (`RESOURCE_TYPES`, `package-manager.js` L86).
pub const PI_RESOURCES: [&str; 4] = ["extensions", "skills", "prompts", "themes"];

/// Most entries in `pi.skills`.
pub const MAX_SKILL_ENTRIES: usize = 64;
/// Most entries in `pi.prompts` (plan 2f Task 6).
pub const MAX_PROMPT_ENTRIES: usize = 64;

/// What a `package.json`'s `pi` key lists, as upstream reads it (pi-coding-agent 1.8.0
/// `package-manager.js` `collectPackageResources`, L2016–2061).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PiResources {
    /// `pi.skills` as written; `Some` exactly when `pi` lists any of [`PI_RESOURCES`]
    /// (`hasManifestResourceFields`, L490–492): the skills are then exactly what it names (none
    /// when it is absent). `None`: the conventional `skills/` directory.
    pub skills: Option<Vec<String>>,
    /// `pi.prompts`, the same way (the conventional directory is `prompts/`).
    pub prompts: Option<Vec<String>>,
    /// Whether `pi.extensions` is present.
    pub extensions: bool,
    /// Whether `pi.themes` is present.
    pub themes: bool,
}

/// Reads the `pi` key (`None` when `package.json` has none). Refuses a `pi.skills` or
/// `pi.prompts` that is not a list of at most 64 path or pattern strings (1-512 bytes each).
/// Needs no `pidroid` key and no extension name: a Pi package's import reads it too (plan 2f
/// Task 6); [`parse_manifest`] adds its own rules.
pub fn pi_resources(pi: Option<&Value>) -> Result<PiResources, String> {
    let Some(pi) = pi else {
        return Ok(PiResources::default());
    };
    let listed = PI_RESOURCES.iter().any(|k| pi.get(*k).is_some());
    let entries = |key: &str, max: usize| -> Result<Option<Vec<String>>, String> {
        if !listed {
            return Ok(None);
        }
        resource_entries(&format!("pi.{key}"), pi.get(key), max).map(Some)
    };
    Ok(PiResources {
        skills: entries("skills", MAX_SKILL_ENTRIES)?,
        prompts: entries("prompts", MAX_PROMPT_ENTRIES)?,
        extensions: pi.get("extensions").is_some(),
        themes: pi.get("themes").is_some(),
    })
}

/// `pi.<key>` (`field`): a list of strings (paths, globs, `!`/`+`/`-` patterns), or nothing
/// when absent.
fn resource_entries(field: &str, v: Option<&Value>, max: usize) -> Result<Vec<String>, String> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    let Value::Array(list) = v else {
        return Err(format!("{field}: not a list of strings"));
    };
    if list.len() > max {
        return Err(format!("{field}: {} entries; at most {max}", list.len()));
    }
    list.iter()
        .enumerate()
        .map(|(i, e)| match e {
            Value::String(s) if !s.is_empty() && s.len() <= 512 => Ok(s.clone()),
            _ => Err(format!("{field}[{i}]: not a path or pattern string")),
        })
        .collect()
}

/// `^[a-z0-9-]{1,64}$`.
pub(crate) fn is_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `^[0-9A-Za-z][0-9A-Za-z.+-]{0,31}$`, not ending `.tmp`: it names the installed version's
/// directory, so it is never `.`, `..` or the name of an install's temporary directory.
pub(crate) fn is_version(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && !s.ends_with(".tmp")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
}

/// A tool name, as model APIs accept them: `^[A-Za-z0-9_-]{1,64}$`.
fn is_tool_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// The prefix of PiDroid's MCP tools (`mcp__<server>__<tool>`), which no extension may use.
const MCP_TOOL_PREFIX: &str = "mcp__";

/// Refuses an extension's tool name in PiDroid's MCP namespace (plan 2e).
fn mcp_reserved(field: &str, tool: &str) -> Result<(), String> {
    if tool.starts_with(MCP_TOOL_PREFIX) {
        return Err(format!(
            "{field}: {tool} starts with {MCP_TOOL_PREFIX}, which PiDroid keeps for MCP tools"
        ));
    }
    Ok(())
}

/// `obj[key]` as a string; `None` when absent.
fn string<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    field: &str,
) -> Result<Option<&'a str>, String> {
    match obj.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{field}: not a string")),
    }
}

/// A path inside the extension (`./a/b.ts` or `a/b.ts`), with the snapshot's path rules.
fn relative_path(field: &str, path: &str) -> Result<(), String> {
    check_path(snapshot_key(path)).map_err(|e| format!("{field}: {e}"))
}

fn entries(v: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(Value::Array(list)) = v else {
        return Err("pidroid.extensions: missing or not a list".into());
    };
    if list.is_empty() || list.len() > MAX_ENTRIES {
        return Err(format!(
            "pidroid.extensions: {} entries; 1 to {MAX_ENTRIES}",
            list.len()
        ));
    }
    let mut out: Vec<String> = Vec::new();
    for (i, e) in list.iter().enumerate() {
        let field = format!("pidroid.extensions[{i}]");
        let Value::String(path) = e else {
            return Err(format!("{field}: not a string"));
        };
        relative_path(&field, path)?;
        if !(path.ends_with(".ts") || path.ends_with(".js")) {
            return Err(format!("{field}: {path:?} is not a .ts or .js file"));
        }
        if out.iter().any(|p| snapshot_key(p) == snapshot_key(path)) {
            return Err(format!("{field}: {path:?} is listed twice"));
        }
        out.push(path.clone());
    }
    Ok(out)
}

fn capabilities(v: &Value) -> Result<BTreeMap<String, Vec<Value>>, String> {
    let Value::Object(tools) = v else {
        return Err("pidroid.capabilities: not an object".into());
    };
    let mut out = BTreeMap::new();
    for (tool, list) in tools {
        let field = format!("pidroid.capabilities.{tool}");
        if !is_tool_name(tool) {
            return Err(format!(
                "{field}: {tool:?} is not a tool name (1-64 characters of [A-Za-z0-9_-])"
            ));
        }
        mcp_reserved(&field, tool)?;
        let Value::Array(requests) = list else {
            return Err(format!("{field}: not a list of requests"));
        };
        if requests.is_empty() {
            return Err(format!("{field}: an empty list"));
        }
        for (i, r) in requests.iter().enumerate() {
            check_request(&format!("{field}[{i}]"), r)?;
        }
        out.insert(tool.clone(), requests.clone());
    }
    Ok(out)
}

fn tool_views(v: &Value) -> Result<Value, String> {
    let Value::Object(views) = v else {
        return Err("pidroid.toolViews: not an object".into());
    };
    for (tool, view) in views {
        let field = format!("pidroid.toolViews.{tool}");
        if !is_tool_name(tool) {
            return Err(format!(
                "{field}: {tool:?} is not a tool name (1-64 characters of [A-Za-z0-9_-])"
            ));
        }
        mcp_reserved(&field, tool)?;
        // `check_tool_view` names the view's field first (`icon: …`); serde's errors do not.
        crate::a2ui::check_tool_view(view).map_err(|e| {
            let sep = if e.split_once(':').is_some_and(|(f, _)| !f.contains(' ')) {
                "."
            } else {
                ": "
            };
            format!("{field}{sep}{e}")
        })?;
    }
    Ok(v.clone())
}

/// A string field of a request template: a literal or a placeholder (`{args.<key>}`).
enum Field<'a> {
    Literal(&'a str),
    Placeholder,
}

impl<'a> Field<'a> {
    fn literal(&self) -> Option<&'a str> {
        match self {
            Self::Literal(s) => Some(s),
            Self::Placeholder => None,
        }
    }
}

/// Whether `s` is exactly `{args.<key>}`, key `^[A-Za-z0-9_]{1,64}$`.
fn is_placeholder(s: &str) -> bool {
    s.strip_prefix("{args.")
        .and_then(|k| k.strip_suffix('}'))
        .is_some_and(|k| {
            (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

/// Refuses a string that looks like a placeholder but is not one (`{args.a-b}`,
/// `/files/{args.x}`): only a whole value can be one.
fn not_a_bad_placeholder(field: &str, s: &str) -> Result<(), String> {
    if s.contains("{args.") && !is_placeholder(s) {
        return Err(format!(
            "{field}: {s:?} is not a placeholder: a placeholder is a whole value \
             \"{{args.<key>}}\", key 1-64 characters of [A-Za-z0-9_]"
        ));
    }
    Ok(())
}

/// The fields a request of `kind` may have, besides `kind`: (required, optional).
fn fields_of(kind: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match kind {
        "fs" => (&["op", "path"], &["mount"]),
        "net" => (&[], &["origin", "method", "url"]),
        "secret" => (&["name"], &[]),
        "surface" => (&[], &[]),
        "device" => (&["op"], &["args"]),
        "model" => (&["provider"], &[]),
        "mcp" => (&["server", "tool"], &[]),
        _ => return None,
    })
}

const KINDS: &str = "fs, net, secret, surface, device, model, mcp";

/// Checks one request template at `at` (`pidroid.capabilities.<tool>[i]`).
fn check_request(at: &str, r: &Value) -> Result<(), String> {
    let Value::Object(obj) = r else {
        return Err(format!("{at}: not an object"));
    };
    let kind = match obj.get("kind") {
        None => return Err(format!("{at}.kind: missing")),
        Some(Value::String(k)) => k.as_str(),
        Some(_) => return Err(format!("{at}.kind: not a string")),
    };
    let Some((required, optional)) = fields_of(kind) else {
        return Err(format!("{at}.kind: unknown kind {kind:?} (one of {KINDS})"));
    };
    for k in obj.keys() {
        if k != "kind" && !required.contains(&k.as_str()) && !optional.contains(&k.as_str()) {
            return Err(format!("{at}.{k}: not a field of a {kind} request"));
        }
    }
    if let Some(k) = required.iter().find(|k| !obj.contains_key(**k)) {
        return Err(format!("{at}.{k}: missing"));
    }
    // A string field: non-empty, a literal or (where `placeholder`) a placeholder.
    let field = |key: &str, placeholder: bool| -> Result<Option<Field<'_>>, String> {
        let f = format!("{at}.{key}");
        match obj.get(key) {
            None => Ok(None),
            Some(Value::String(s)) if !s.is_empty() => {
                if is_placeholder(s) {
                    if !placeholder {
                        return Err(format!("{f}: a placeholder is not allowed here"));
                    }
                    return Ok(Some(Field::Placeholder));
                }
                not_a_bad_placeholder(&f, s)?;
                Ok(Some(Field::Literal(s)))
            }
            Some(_) => Err(format!("{f}: not a non-empty string")),
        }
    };
    let bad = |key: &str, e: String| format!("{at}.{key}: {e}");
    match kind {
        "fs" => {
            let mount = match field("mount", false)? {
                Some(f) => {
                    let m = f.literal().unwrap_or_default();
                    Some(
                        Mount::parse(m)
                            .ok_or_else(|| bad("mount", format!("unknown mount {m:?}")))?,
                    )
                }
                None => None,
            };
            let o = field("op", false)?
                .and_then(|f| f.literal())
                .unwrap_or_default();
            let op =
                FsOp::parse(o).ok_or_else(|| bad("op", format!("{o:?} is not read or write")))?;
            if let Some(path) = field("path", true)?.and_then(|f| f.literal()) {
                fs_path(mount, op, path).map_err(|e| bad("path", e))?;
            }
        }
        "net" => {
            let origin = field("origin", true)?;
            let method = field("method", true)?;
            let url = field("url", true)?;
            if origin.is_none() && url.is_none() {
                return Err(bad(
                    "origin",
                    "missing (give an origin, a url or both)".into(),
                ));
            }
            if method.is_some() && url.is_none() {
                return Err(bad("method", "a method needs a url".into()));
            }
            let origin = match origin.as_ref().and_then(Field::literal) {
                Some(o) => Some(normalize_origin(o).map_err(|e| bad("origin", e.0))?),
                None => None,
            };
            if let Some(m) = method.as_ref().and_then(Field::literal) {
                if !m.bytes().all(|b| b.is_ascii_alphabetic()) {
                    return Err(bad("method", format!("bad HTTP method {m:?}")));
                }
            }
            if let Some(u) = url.as_ref().and_then(Field::literal) {
                let parsed = parse_http_url("url", u).map_err(|e| bad("url", e.0))?;
                if let Some(origin) = origin {
                    let method = method.as_ref().and_then(Field::literal).unwrap_or("GET");
                    CapabilityRequest::new(
                        Capability::Net { origin },
                        Params::Net {
                            method: method.to_owned(),
                            url: parsed.to_string(),
                        },
                    )
                    .map_err(|e| bad("url", e.0))?;
                }
            }
        }
        "device" => {
            let o = field("op", false)?
                .and_then(|f| f.literal())
                .unwrap_or_default();
            let op = DeviceOp::parse(o).ok_or_else(|| {
                bad(
                    "op",
                    format!("{o:?} is not share, intents.open, notify.post or calendar.read"),
                )
            })?;
            let args = match obj.get("args") {
                None => Value::Object(Map::new()),
                Some(a @ Value::Object(_)) => a.clone(),
                Some(_) => return Err(bad("args", "not an object".into())),
            };
            let mut placeholders = false;
            for (k, v) in args.as_object().into_iter().flatten() {
                let f = format!("{at}.args.{k}");
                match v {
                    Value::String(s) if is_placeholder(s) => placeholders = true,
                    Value::String(s) => not_a_bad_placeholder(&f, s)?,
                    v => nested_literal(&f, v)?,
                }
            }
            // With a placeholder, the filled arguments are checked by `broker_check`.
            if !placeholders {
                crate::device::validate(op, &args).map_err(|e| bad("args", e))?;
            }
        }
        "secret" => identifier(&field, &bad, "name")?,
        "model" => identifier(&field, &bad, "provider")?,
        // No `args` in a template: the request carries `{}`, deliberately, and a "Once" answer
        // binds exactly that (egress checks the real arguments against it).
        "mcp" => {
            identifier(&field, &bad, "server")?;
            identifier(&field, &bad, "tool")?;
        }
        _ => {} // surface: no fields
    }
    Ok(())
}

/// A literal identifier field (secret name, provider, MCP server or tool), if literal.
fn identifier<'a>(
    field: &impl Fn(&str, bool) -> Result<Option<Field<'a>>, String>,
    bad: &impl Fn(&str, String) -> String,
    key: &str,
) -> Result<(), String> {
    if let Some(s) = field(key, true)?.and_then(|f| f.literal()) {
        if !is_identifier(s) {
            return Err(bad(
                key,
                format!("{s:?} is not 1-128 characters of [A-Za-z0-9._-]"),
            ));
        }
    }
    Ok(())
}

/// A value nested in a device request's `args`: no placeholder anywhere in it.
fn nested_literal(field: &str, v: &Value) -> Result<(), String> {
    match v {
        Value::String(s) if s.contains("{args.") => Err(format!(
            "{field}: {s:?}: placeholders are allowed only as top-level argument values"
        )),
        Value::Array(a) => a.iter().try_for_each(|v| nested_literal(field, v)),
        Value::Object(o) => o.values().try_for_each(|v| nested_literal(field, v)),
        _ => Ok(()),
    }
}

/// A literal `fs` path: absolute, and inside `mount`, or inside some mount when `mount` is
/// omitted (the runtime derives it the same way).
fn fs_path(mount: Option<Mount>, op: FsOp, path: &str) -> Result<(), String> {
    let request = |mount| {
        CapabilityRequest::new(
            Capability::Fs { mount, op },
            Params::Fs {
                path: path.to_owned(),
            },
        )
    };
    if let Some(m) = mount {
        return request(m).map(drop).map_err(|e| e.0);
    }
    if !path.starts_with('/') {
        return Err(format!("{path:?} must be absolute (or a placeholder)"));
    }
    const ALL: [Mount; 6] = [
        Mount::Files,
        Mount::Inbox,
        Mount::Workspace,
        Mount::Extensions,
        Mount::Shared,
        Mount::Resources,
    ];
    let mut first = None;
    for m in ALL {
        match request(m) {
            Ok(_) => return Ok(()),
            Err(e) => {
                first.get_or_insert(e.0);
            }
        }
    }
    // A path the request itself refuses (`..` above `/`, a control character) says why;
    // otherwise it is outside every mount.
    match first {
        Some(e) if !e.contains("is outside") => Err(e),
        _ => Err(format!("{path:?} is not inside any mount")),
    }
}
