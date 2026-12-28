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
//!   "toolViews": { "<tool>": { "displayName": …, "icon": …, "summary": … } },
//!   "providers": { "ext-<id>": { "name": …, "key": …, "origins": […] } },
//!   "secrets": { "<name>": { "label": …, "origins": […], "auth": […] } }
//! }
//! ```
//!
//! `providers` is [`super::providers`]'s, and `secrets` [`super::secrets`]'s.
//!
//! A request template ([`Template`]) is `{verb, path | file | url, method?, args?}` (Phase 6
//! design "Extension manifests"): a canonical path, or `file` (a VFS path) or `url` (an
//! `http(s)` URL) that the runtime (`resolveTemplate`) turns into one. A string field may be
//! exactly `"{args.<key>}"`, filled from the call's arguments before `broker_check` validates
//! the full request; placeholders are refused in `verb`, and inside `args` only top-level values
//! may be one. Every literal field is validated here, with [`Request`]'s rules.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::providers::{parse_providers, ExtProviderDecl};
use super::secrets::{parse_secrets, ExtSecretDecl};
use super::snapshot::{check_path, snapshot_key};
use crate::broker::path::{Root, Verb};
use crate::broker::request::Request;

/// What an error says first when an extension is written for an older PiDroid (`OLD_STYLE_MARK` in
/// `runtime-js/src/pidroid/ui.ts` too).
pub(crate) const OLD_STYLE_MARK: &str = "old-style extension: ";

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
    /// `pidroid.declares`: for each tool whose permissions the extension computes (its entry's
    /// `permissions` export), what those requests may ask for: `fs`, `net` (any site),
    /// `net:<origin>`, `<verb> /device/<source>` (a device source's ops with that verb) or
    /// `<verb> /ext/<name>/<path>` (a permission of the extension's own). Empty for a tool that
    /// asks for nothing. An installed version of an older PiDroid may list `named:<key>`.
    pub declares: BTreeMap<String, Vec<String>>,
    /// `pidroid.toolViews` (`{}` when absent): each view checked by
    /// [`crate::a2ui::check_tool_view`].
    pub tool_views: Value,
    /// `pidroid.providers` (empty when absent): the model providers the extension declares,
    /// checked by [`parse_providers`], in the order the object iterates (by id).
    pub providers: Vec<ExtProviderDecl>,
    /// `pidroid.secrets` (empty when absent): the secrets the extension declares, checked by
    /// [`parse_secrets`], by name.
    pub secrets: Vec<ExtSecretDecl>,
    /// `pi.skills` as written (plan 2d Task 7), `Some` when `pi` lists any resource
    /// (`extensions`, `skills`, `prompts` or `themes`: upstream pi-coding-agent 1.8.0
    /// `hasManifestResourceFields`, `dist/core/package-manager.js` L490–492), so the package's
    /// skills are then exactly the ones `pi.skills` names (none when it is absent); `None`: the
    /// conventional `skills/` directory ([`crate::ext::skills::extension_skills`]).
    pub pi_skills: Option<Vec<String>>,
}

/// The keys `pidroid` may have.
const PIDROID_KEYS: [&str; 7] = [
    "extensions",
    "test",
    "capabilities",
    "declares",
    "toolViews",
    "providers",
    "secrets",
];

/// Parses and checks `package.json`. The error starts with the field it is about
/// (`version: …`, `pidroid.capabilities.fetch[0].mount: …`).
pub fn parse_manifest(package_json: &[u8]) -> Result<Manifest, String> {
    let m = parse_installed_manifest(package_json)?;
    refuse_old_style(&m)?;
    Ok(m)
}

/// [`parse_manifest`] of an installed version, which an older PiDroid may have taken: it reads in
/// that PiDroid's form too, so that the version can be told apart from a damaged one and copied to be
/// rewritten. It is not loaded: its re-test refuses it ([`refuse_old_style`]).
pub(crate) fn parse_installed_manifest(package_json: &[u8]) -> Result<Manifest, String> {
    let m = parse_manifest_any_name(package_json)?;
    if super::is_reserved_name(&m.name) {
        return Err(format!(
            "name: {:?} is the name of a built-in or reserved extension",
            m.name
        ));
    }
    Ok(m)
}

/// Refuses what only an older PiDroid takes, with [`OLD_STYLE_MARK`]: a request template with the
/// argument `always_ask` (one on a literal path takes no such argument, or passes it to an MCP
/// tool), or a `named:` item of `pidroid.declares`.
fn refuse_old_style(m: &Manifest) -> Result<(), String> {
    for (tool, templates) in &m.capabilities {
        for (i, t) in templates.iter().enumerate() {
            let filled = t["path"].as_str().is_some_and(is_placeholder);
            if filled && t["args"].get("always_ask").is_some() {
                return Err(format!(
                    "{OLD_STYLE_MARK}pidroid.capabilities.{tool}[{i}].args.always_ask: PiDroid does not take it: to \
                     ask on a card of its own, list a permission of the extension's own in \
                     pidroid.declares and ask for it in the extension's `permissions`"
                ));
            }
        }
    }
    for (tool, items) in &m.declares {
        if let Some(item) = items.iter().find(|i| i.starts_with(NAMED)) {
            let key = &item[NAMED.len()..];
            return Err(format!(
                "{OLD_STYLE_MARK}pidroid.declares.{tool}: {item:?} is gone: list \"call /ext/{}/{key}\" \
                 and use extRequest",
                m.name
            ));
        }
    }
    Ok(())
}

/// [`parse_installed_manifest`] without the reserved-name check, for code that runs before a boot has set the build's
/// built-in names (a restore): loading the extension checks the name.
pub(crate) fn parse_manifest_any_name(package_json: &[u8]) -> Result<Manifest, String> {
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
    let declares = match pidroid.get("declares") {
        None => BTreeMap::new(),
        Some(d) => declares(d, name, &capabilities)?,
    };
    let tool_views = match pidroid.get("toolViews") {
        None => Value::Object(Map::new()),
        Some(v) => tool_views(v)?,
    };
    let providers = match pidroid.get("providers") {
        None => Vec::new(),
        Some(v) => parse_providers(v)?,
    };
    let secrets = match pidroid.get("secrets") {
        None => Vec::new(),
        Some(v) => parse_secrets(v)?,
    };
    Ok(Manifest {
        name: name.to_owned(),
        version: version.to_owned(),
        description,
        entries,
        test: test.to_owned(),
        capabilities,
        declares,
        tool_views,
        providers,
        secrets,
        pi_skills,
    })
}

/// Checks `pidroid.declares`: each tool once, with no templates in `capabilities`.
fn declares(
    v: &Value,
    name: &str,
    capabilities: &BTreeMap<String, Vec<Value>>,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let Value::Object(tools) = v else {
        return Err("pidroid.declares: not an object".into());
    };
    let mut out = BTreeMap::new();
    for (tool, list) in tools {
        let field = format!("pidroid.declares.{tool}");
        if !is_tool_name(tool) {
            return Err(format!(
                "{field}: {tool:?} is not a tool name (1-64 characters of [A-Za-z0-9_-])"
            ));
        }
        mcp_reserved(&field, tool)?;
        if capabilities.contains_key(tool) {
            return Err(format!(
                "{field}: the tool also has request templates in pidroid.capabilities"
            ));
        }
        let Value::Array(items) = list else {
            return Err(format!("{field}: not a list"));
        };
        let mut kinds: Vec<String> = Vec::new();
        for item in items {
            let kind = item
                .as_str()
                .filter(|s| is_declared_kind(s, name))
                .ok_or_else(|| {
                    format!(
                        "{field}: {item} is not \"fs\", \"net\", \"net:<origin>\", \"<verb> \
                         /device/<source>\" (a source with an op of that verb) or \"<verb> \
                         /ext/{name}/<path>\""
                    )
                })?;
            if kinds.iter().any(|k| k == kind) {
                return Err(format!("{field}: {kind:?} twice"));
            }
            kinds.push(kind.to_owned());
        }
        out.insert(tool.clone(), kinds);
    }
    Ok(out)
}

/// The prefix of a `pidroid.declares` item of PiDroid 2.4.0 that names a permission of the
/// extension's own.
const NAMED: &str = "named:";

/// `fs`, `net`, `net:` and an `http(s)` origin written as a URL serializes it, a verb and the
/// root of a device source with an op of that verb, or a verb and a canonical path below
/// `/ext/<name>` with no address; also `named:` and a permission key, which only an installed
/// version keeps ([`refuse_old_style`]).
fn is_declared_kind(s: &str, name: &str) -> bool {
    if let Some(key) = s.strip_prefix(NAMED) {
        return crate::broker::ext_card::is_key(key);
    }
    if let Some((verb, path)) = s.split_once(' ') {
        let Some(verb) = Verb::parse(verb) else {
            return false;
        };
        if let Some(source) = crate::device::decl::sources().get(path) {
            return source.ops.values().any(|op| op.verb == verb);
        }
        return crate::broker::path::parse(path)
            .is_ok_and(|p| p.ext_owner() == Some(name) && p.ext_address().is_none());
    }
    match s.strip_prefix("net:") {
        None => matches!(s, "fs" | "net"),
        Some(origin) => url::Url::parse(origin).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https") && u.origin().ascii_serialization() == origin
        }),
    }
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

/// Whether `s` is exactly `{args.<key>}`, key `^[A-Za-z0-9_]{1,64}$`.
pub(crate) fn is_placeholder(s: &str) -> bool {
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

/// What a request template names: a canonical path, or the `file` and `url` sugar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateTarget {
    /// A canonical resource path, or a placeholder.
    Path(String),
    /// A VFS path (`fs`), or a placeholder; the runtime resolves it against the cwd.
    File(String),
    /// An `http(s)` URL (`net`), or a placeholder.
    Url(String),
}

/// A request template, `{verb, path | file | url, method?, args?}` (Phase 6 design "Extension
/// manifests"): its shape only; [`check_request`] validates its literal fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub verb: Verb,
    pub target: TemplateTarget,
    /// With `url` only: the HTTP method (default `GET`), or a placeholder.
    pub method: Option<String>,
    /// For `device` and `mcp` paths: the arguments, top-level values possibly placeholders.
    pub args: Option<Map<String, Value>>,
}

impl Template {
    /// Reads template `r` at `at` (`pidroid.capabilities.<tool>[i]`), checking its shape.
    pub fn parse(at: &str, r: &Value) -> Result<Self, String> {
        let Value::Object(obj) = r else {
            return Err(format!("{at}: not an object"));
        };
        for k in obj.keys() {
            if !matches!(
                k.as_str(),
                "verb" | "path" | "file" | "url" | "method" | "args"
            ) {
                return Err(format!(
                    "{at}.{k}: not a field of a request template \
                     (verb, path, file, url, method, args)"
                ));
            }
        }
        let string = |key: &str| -> Result<Option<&str>, String> {
            match obj.get(key) {
                None => Ok(None),
                Some(Value::String(s)) if !s.is_empty() => {
                    not_a_bad_placeholder(&format!("{at}.{key}"), s)?;
                    Ok(Some(s.as_str()))
                }
                Some(_) => Err(format!("{at}.{key}: not a non-empty string")),
            }
        };
        let verb = match string("verb")? {
            None => return Err(format!("{at}.verb: missing")),
            Some(v) => Verb::parse(v)
                .ok_or_else(|| format!("{at}.verb: {v:?} is not read, write or call"))?,
        };
        let targets = [
            string("path")?.map(|p| TemplateTarget::Path(p.to_owned())),
            string("file")?.map(|p| TemplateTarget::File(p.to_owned())),
            string("url")?.map(|p| TemplateTarget::Url(p.to_owned())),
        ];
        let mut given = targets.into_iter().flatten();
        let Some(target) = given.next() else {
            return Err(format!("{at}.path: missing (give a path, a file or a url)"));
        };
        if given.next().is_some() {
            return Err(format!("{at}: give one of path, file and url"));
        }
        let method = string("method")?.map(str::to_owned);
        if method.is_some() && !matches!(target, TemplateTarget::Url(_)) {
            return Err(format!("{at}.method: a method needs a url"));
        }
        let args = match obj.get("args") {
            None => None,
            Some(Value::Object(a)) => Some(a.clone()),
            Some(_) => return Err(format!("{at}.args: not an object")),
        };
        if args.is_some() && !matches!(target, TemplateTarget::Path(_)) {
            return Err(format!("{at}.args: arguments need a path"));
        }
        Ok(Self {
            verb,
            target,
            method,
            args,
        })
    }
}

/// Checks one request template at `at` (`pidroid.capabilities.<tool>[i]`): its shape, then
/// every literal field with the broker's rules ([`Request`]); a template without placeholders
/// must be a valid request as written.
fn check_request(at: &str, r: &Value) -> Result<(), String> {
    let t = Template::parse(at, r)?;
    let bad = |key: &str, e: String| format!("{at}.{key}: {e}");
    match &t.target {
        TemplateTarget::File(f) => {
            if is_placeholder(f) {
                return Ok(());
            }
            if !f.starts_with('/') {
                return Err(bad(
                    "file",
                    format!("{f:?} must be absolute (or a placeholder)"),
                ));
            }
            Request::fs(t.verb, f).map_err(|e| bad("file", e.0))?;
        }
        TemplateTarget::Url(u) => {
            let method = t.method.as_deref().unwrap_or("GET");
            if is_placeholder(method) || is_placeholder(u) {
                if !is_placeholder(method) {
                    let fits = Verb::for_method(&method.to_ascii_uppercase()) == t.verb;
                    if !fits {
                        return Err(bad(
                            "method",
                            format!("{method} is not a {} request", t.verb.as_str()),
                        ));
                    }
                }
                if !is_placeholder(u) {
                    Request::net("GET", u).map_err(|e| bad("url", e.0))?;
                }
                return Ok(());
            }
            let req = Request::net(method, u).map_err(|e| bad("url", e.0))?;
            if req.verb() != t.verb {
                return Err(bad(
                    "verb",
                    format!(
                        "a {method} request is {}, not {}",
                        req.verb().as_str(),
                        t.verb.as_str()
                    ),
                ));
            }
        }
        TemplateTarget::Path(p) => {
            if is_placeholder(p) {
                // The path may fill to one of the extension's own, which only its code asks for
                // (`pidroid.declares`), not a template. Such a request always has a card.
                if t.args.as_ref().is_some_and(|a| a.contains_key("card")) {
                    return Err(bad(
                        "args",
                        "a request with a placeholder path cannot ask for the extension's own \
                         permission"
                            .into(),
                    ));
                }
                return Ok(());
            }
            let path = crate::broker::path::parse(p).map_err(|e| bad("path", e.0))?;
            if path.root() == Root::Ext {
                return Err(bad(
                    "path",
                    "an extension's own permission is asked for in its code (pidroid.declares), \
                     not by a template"
                        .into(),
                ));
            }
            let mut placeholders = false;
            for (k, v) in t.args.iter().flatten() {
                let f = format!("{at}.args.{k}");
                match v {
                    Value::String(s) if is_placeholder(s) => placeholders = true,
                    Value::String(s) => not_a_bad_placeholder(&f, s)?,
                    v => nested_literal(&f, v)?,
                }
            }
            if t.args.is_some() && !matches!(path.root(), Root::Device | Root::Mcp) {
                return Err(bad(
                    "args",
                    "only device and mcp requests take arguments".into(),
                ));
            }
            if path.root() == Root::Mcp && t.verb != Verb::Call {
                return Err(bad("verb", "an MCP tool is called (\"call\")".into()));
            }
            // With a placeholder, the filled arguments are checked by `broker_check`. No `args`
            // on an MCP template: the request carries `{}`, deliberately, and a "Once" answer
            // pins exactly that (egress checks the real arguments against it).
            if !placeholders {
                let args = t.args.clone().map(Value::Object);
                Request::new(t.verb, path, args).map_err(|e| bad("path", e.0))?;
            } else if path.root() == Root::Device {
                let src = crate::device::decl::sources()
                    .get(path.as_str())
                    .ok_or_else(|| bad("path", format!("{p:?} is not a device source")))?;
                if let Some(Value::String(op)) = t.args.as_ref().and_then(|a| a.get("op")) {
                    let o = src
                        .ops
                        .get(op)
                        .ok_or_else(|| bad("args.op", format!("{p} has no op {op:?}")))?;
                    if o.verb != t.verb {
                        return Err(bad("verb", format!("{p} {op} is {}", o.verb.as_str())));
                    }
                }
            }
        }
    }
    Ok(())
}

/// A value nested in a request template's `args`: no placeholder anywhere in it.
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
