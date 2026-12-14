//! The result contract of a device call (Phase 6 design "The result contract", B43, B46; P8,
//! P29, P32). A device host call resolves with one JSON value typed by the op's result schema,
//! or rejects with one typed [`DeviceError`]; Rust never writes text for the agent.
//!
//! [`check_reply`] runs the contract's steps on Kotlin's raw reply: its size, its JSON (an
//! `{"error": …}` reply becomes a typed error), the excluded columns ([`strip_excluded`]), for a
//! call a list's entries one by one (step 4: coverage, the entry schema, `maxRows` and the
//! limit, `truncated` and `notes`; P6, P10) or a single result's item (P9), and the whole value
//! against the op's schema.
//!
//! The result schemas (`core/schema/device/`) are compiled in from `include_str!` and each is
//! compiled once into a `jsonschema` validator (draft 2020-12). They reference each other only
//! by relative paths (`../notes.json`), resolved in memory: `jsonschema` is built without its
//! HTTP and file resolvers and every validator is built offline, so a remote or file `$ref`
//! cannot compile.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::decl::{ItemRef, ListDecl, Op, ResultDecl, Source};

/// A Kotlin error text is cut to this many characters (design "The Kotlin handler contract").
pub const MAX_DETAIL_CHARS: usize = 500;

/// Where a result schema lives, for `$ref` resolution only: `pidroid:/device/<name>`. The scheme
/// is no network or file scheme, so nothing is ever fetched from it.
const SCHEMA_BASE: &str = "pidroid:/device/";

/// The release result schemas: name (relative to `core/schema/device/`) and text. `error.json` is
/// [`DeviceError`]'s shape, the error branch of the generated tool schemas (preflight H8).
const RELEASE_SCHEMAS: &[(&str, &str)] = &[
    (
        "error.json",
        include_str!("../../../schema/device/error.json"),
    ),
    (
        "shown.json",
        include_str!("../../../schema/device/shown.json"),
    ),
    (
        "notes.json",
        include_str!("../../../schema/device/notes.json"),
    ),
    (
        "calendar/jscalendar-event.json",
        include_str!("../../../schema/device/calendar/jscalendar-event.json"),
    ),
    (
        "calendar/jmap-calendar.json",
        include_str!("../../../schema/device/calendar/jmap-calendar.json"),
    ),
    (
        "calendar/list.json",
        include_str!("../../../schema/device/calendar/list.json"),
    ),
    (
        "calendar/events.json",
        include_str!("../../../schema/device/calendar/events.json"),
    ),
    (
        "calendar/event.json",
        include_str!("../../../schema/device/calendar/event.json"),
    ),
];

/// The test source's result schemas (P32): compiled only with test hooks.
#[cfg(feature = "test-hooks")]
const TEST_SCHEMAS: &[(&str, &str)] = &[
    (
        "test-items/list.json",
        include_str!("../../../schema/tests/device/test-items/list.json"),
    ),
    (
        "test-items/items.json",
        include_str!("../../../schema/tests/device/test-items/items.json"),
    ),
    (
        "test-items/entry.json",
        include_str!("../../../schema/tests/device/test-items/entry.json"),
    ),
    (
        "test-items/rows.json",
        include_str!("../../../schema/tests/device/test-items/rows.json"),
    ),
];
#[cfg(not(feature = "test-hooks"))]
const TEST_SCHEMAS: &[(&str, &str)] = &[];

/// Every result schema compiled into this build, by name.
pub fn schema_files() -> BTreeMap<String, String> {
    RELEASE_SCHEMAS
        .iter()
        .chain(TEST_SCHEMAS)
        .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
        .collect()
}

/// The URI a schema file is known by while `$ref`s are resolved.
pub(crate) fn schema_uri(name: &str) -> String {
    format!("{SCHEMA_BASE}{name}")
}

/// The name of the schema file `uri` names, if it is one of [`SCHEMA_BASE`]'s.
pub(crate) fn schema_name(uri: &str) -> Option<&str> {
    uri.strip_prefix(SCHEMA_BASE)
}

/// Parses every schema file; `Err` names the first that is not JSON.
pub(crate) fn parse_schemas(
    files: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Value>, String> {
    files
        .iter()
        .map(|(name, text)| {
            serde_json::from_str(text)
                .map(|v| (name.clone(), v))
                .map_err(|e| format!("result schema {name} is not JSON: {e}"))
        })
        .collect()
}

/// The schemas as one in-memory registry, so a relative `$ref` between them resolves.
pub(crate) fn registry(
    schemas: &BTreeMap<String, Value>,
) -> Result<jsonschema::Registry<'static>, String> {
    jsonschema::Registry::new()
        .draft(jsonschema::Draft::Draft202012)
        .extend(
            schemas
                .iter()
                .map(|(name, schema)| (schema_uri(name), schema.clone())),
        )
        .and_then(|b| b.prepare())
        .map_err(|e| format!("the result schemas do not resolve: {e}"))
}

/// `schema` (the file `name`) compiled against `registry`: draft 2020-12, offline.
pub(crate) fn compile(
    registry: &jsonschema::Registry<'_>,
    name: &str,
    schema: &Value,
) -> Result<jsonschema::Validator, String> {
    jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .with_registry(registry)
        .with_base_uri(schema_uri(name))
        .offline()
        .build(schema)
        .map_err(|e| format!("result schema {name} does not compile: {e}"))
}

/// The validator of the result schema `schema` (a name under `core/schema/device/`), compiled
/// once per build from [`schema_files`].
pub fn validator(schema: &str) -> Result<&'static jsonschema::Validator, String> {
    /// Each schema's validator, or why it does not compile; `Err` when the files do not parse
    /// or resolve together.
    type Compiled = Result<BTreeMap<String, Result<jsonschema::Validator, String>>, String>;
    static VALIDATORS: OnceLock<Compiled> = OnceLock::new();
    let all = VALIDATORS.get_or_init(|| {
        let schemas = parse_schemas(&schema_files())?;
        let registry = registry(&schemas)?;
        Ok(schemas
            .iter()
            .map(|(name, s)| (name.clone(), compile(&registry, name, s)))
            .collect())
    });
    match all {
        Err(e) => Err(e.clone()),
        Ok(all) => match all.get(schema) {
            Some(Ok(v)) => Ok(v),
            Some(Err(e)) => Err(e.clone()),
            None => Err(format!("no result schema {schema}")),
        },
    }
}

/// A device call's typed refusal or failure (B46; Values "Error codes"). It crosses the host
/// boundary as `DeviceError ` and its JSON, `{code, …fields}` (P29).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "code",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DeviceError {
    /// The request needs a grant and no card could be shown.
    CapabilityRequired { verb: String, path: String },
    /// Denied, by a grant or on the card.
    CapabilityDenied { verb: String, path: String },
    /// A choices request whose intersection with the covered items is empty.
    NoneAllowed { items: Vec<String> },
    /// Android's runtime permission is off.
    PermissionOff { source: String, permission: String },
    /// The source's hour window is full.
    RateLimited { source: String, retry_after_ms: u64 },
    /// An argument fails its kind or rule.
    InvalidArgs { arg: String, rule: String },
    /// No Kotlin handler for the source.
    Unsupported { source: String },
    /// Kotlin failed, or its reply broke the contract: Kotlin's message as data, at most
    /// [`MAX_DETAIL_CHARS`] characters.
    DeviceError { detail: String },
}

impl DeviceError {
    /// `device_error` with `detail` cut to [`MAX_DETAIL_CHARS`] characters.
    pub fn failed(detail: &str) -> Self {
        Self::DeviceError {
            detail: detail.chars().take(MAX_DETAIL_CHARS).collect(),
        }
    }

    /// The error a host-call error text ([`DeviceError::to_host_error`]) holds; `None` for any
    /// other text.
    pub fn from_host_error(text: &str) -> Option<Self> {
        serde_json::from_str(text.strip_prefix("DeviceError ")?).ok()
    }

    /// The host-call error text (P29): `DeviceError ` followed by the JSON `{code, …}`.
    pub fn to_host_error(&self) -> String {
        format!(
            "DeviceError {}",
            serde_json::to_string(self).expect("a DeviceError serializes")
        )
    }
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_host_error())
    }
}

impl std::error::Error for DeviceError {}

/// What a call's reply is checked against beyond its schema (design "The result contract" step
/// 4): the items the call may see and the most entries it asked for.
pub struct ListCheck<'a> {
    /// Whether the call covers item `id` (for a templated op, only its filled path's item).
    pub covered: &'a dyn Fn(&str) -> bool,
    /// The call's `limitArg`, or that argument's declared default (preflight H9).
    pub limit: Option<usize>,
}

/// The `device_error` of a single result naming an item other than its call's (P9).
pub const ANOTHER_ITEM: &str = "reply names another item";

/// Kotlin's reply `raw` to `op` of `src`, checked (design "The result contract"):
///
/// 1. at most `replyBytes` (else `device_error {detail: "reply too large"}`);
/// 2. JSON; an `{"error": …}` reply as its typed error (`"permission"` → `permission_off` for a
///    source with an Android permission, `device_error {detail: "permission"}` without one
///    (6a preflight H16); `"unsupported"` → `unsupported`; any other text → `device_error` with
///    it, cut to [`MAX_DETAIL_CHARS`]);
/// 3. `excludeColumns` dropped at any depth;
/// 4. with `list` (a call), for a `list` result: an entry whose item (`list.item`) is not
///    covered is dropped and counted into `uncoveredCount`; one that names no item (preflight
///    H10) or fails the entry schema is dropped and counted in a `{kind: "invalid", count}`
///    note after Kotlin's notes; at most `min(maxRows, limit)` are kept, and `truncated` is
///    Kotlin's or Rust's cut. For a single result with an `item`, every item it names must be
///    covered (a templated call covers only its path's item), else `device_error {detail:
///    "reply names another item"}` (P9, preflight H3). Without `list` (the picker's list, a
///    debug check) none of this runs;
/// 5. on every `list` result, `truncated: false`, `notes: []` and an `uncoveredCount` of 0 are
///    written where the reply has none (preflight H1); then the whole value must be valid
///    against the op's schema (else `device_error` naming the failing schema path).
///
/// Additional properties and long strings pass unchanged.
pub fn check_reply(
    op: &Op,
    src: &Source,
    raw: &str,
    list: Option<&ListCheck>,
) -> Result<Value, DeviceError> {
    if raw.len() > op.reply_bytes {
        return Err(DeviceError::failed("reply too large"));
    }
    let mut v: Value = serde_json::from_str(raw)
        .map_err(|e| DeviceError::failed(&format!("reply is not JSON: {e}")))?;
    if let Some(e) = v.get("error") {
        return Err(match e.as_str() {
            Some("permission") => match &src.android_permission {
                Some(p) => DeviceError::PermissionOff {
                    source: src.path.clone(),
                    permission: p.name.clone(),
                },
                None => DeviceError::failed("permission"),
            },
            Some("unsupported") => DeviceError::Unsupported {
                source: src.path.clone(),
            },
            Some(text) => DeviceError::failed(text),
            None => DeviceError::failed("the device call failed"),
        });
    }
    strip_excluded(&mut v, &src.exclude_columns);
    let ResultDecl::Json {
        schema,
        list: list_decl,
        item,
    } = &op.result
    else {
        return Err(DeviceError::failed("file results are not built"));
    };
    let validator = validator(schema).map_err(|e| DeviceError::failed(&e))?;
    match (list_decl, item, list) {
        (Some(decl), _, Some(check)) => check_entries(&mut v, decl, check, validator),
        (None, Some(item), Some(check)) => check_item(&v, item, check)?,
        _ => {}
    }
    if let Some(decl) = list_decl {
        fill_list_fields(&mut v, decl);
    }
    if let Err(e) = validator.validate(&v) {
        return Err(DeviceError::failed(&format!(
            "reply does not match {schema} at {} (value at {:?})",
            e.evaluation_path(),
            e.instance_path().as_str()
        )));
    }
    Ok(v)
}

/// P9: the single result `v` names items, every one covered.
fn check_item(v: &Value, item: &ItemRef, check: &ListCheck) -> Result<(), DeviceError> {
    match item.ids(v) {
        Some(ids) if ids.iter().all(|id| (check.covered)(id)) => Ok(()),
        _ => Err(DeviceError::failed(ANOTHER_ITEM)),
    }
}

/// Step 4 on the list at `decl.pointer` of `v` (left alone when it is not an array: the schema
/// check names it).
fn check_entries(
    v: &mut Value,
    decl: &ListDecl,
    check: &ListCheck,
    validator: &jsonschema::Validator,
) {
    // The entries the schema refuses, by index: the errors inside an entry of the list.
    let mut refused = std::collections::BTreeSet::new();
    let prefix = format!("{}/", decl.pointer);
    for e in validator.iter_errors(v) {
        let at = e.instance_path().as_str().to_owned();
        if let Some(index) = at
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split('/').next())
            .and_then(|i| i.parse::<usize>().ok())
        {
            refused.insert(index);
        }
    }
    let Some(Value::Array(entries)) = v.pointer_mut(&decl.pointer) else {
        return;
    };
    let (mut uncovered, mut invalid) = (0usize, 0usize);
    let mut kept = Vec::with_capacity(entries.len());
    for (index, entry) in std::mem::take(entries).into_iter().enumerate() {
        if let Some(item) = &decl.item {
            match item.ids(&entry) {
                None => {
                    invalid += 1;
                    continue;
                }
                Some(ids) if !ids.iter().all(|id| (check.covered)(id)) => {
                    uncovered += 1;
                    continue;
                }
                Some(_) => {}
            }
        }
        if refused.contains(&index) {
            invalid += 1;
            continue;
        }
        kept.push(entry);
    }
    let cap = decl
        .max_rows
        .unwrap_or(usize::MAX)
        .min(check.limit.unwrap_or(usize::MAX));
    let cut = kept.len() > cap;
    kept.truncate(cap);
    *entries = kept;
    let Value::Object(top) = v else {
        return;
    };
    if cut {
        top.insert("truncated".into(), Value::Bool(true));
    }
    if invalid > 0 {
        // Notes that are not a list stay as they are: the schema check refuses the reply.
        if let Value::Array(notes) = top
            .entry("notes")
            .or_insert_with(|| Value::Array(Vec::new()))
        {
            notes.push(serde_json::json!({"kind": "invalid", "count": invalid}));
        }
    }
    if let Some(name) = decl.uncovered_count.as_deref().and_then(top_name) {
        top.insert(name, Value::from(uncovered));
    }
}

/// Preflight H1: on a list result, the fields Rust owns, where the reply has none.
fn fill_list_fields(v: &mut Value, decl: &ListDecl) {
    let Value::Object(top) = v else {
        return;
    };
    top.entry("truncated").or_insert(Value::Bool(false));
    top.entry("notes")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(name) = decl.uncovered_count.as_deref().and_then(top_name) {
        top.entry(name).or_insert(Value::from(0));
    }
}

/// The property a one-segment JSON Pointer names (the lint keeps `uncoveredCount` at the top).
fn top_name(pointer: &str) -> Option<String> {
    let name = pointer.strip_prefix('/')?;
    (!name.contains('/')).then(|| name.replace("~1", "/").replace("~0", "~"))
}

/// Drops every object key of `v`, at any depth, that names an excluded column (B40): written
/// plainly or after the vendor prefix `pidroid.app:`; an `exclude` entry is an exact name, or a
/// prefix ending in `*`.
pub fn strip_excluded(v: &mut Value, exclude: &[String]) {
    if exclude.is_empty() {
        return;
    }
    match v {
        Value::Object(map) => {
            map.retain(|k, _| !excluded(k, exclude));
            for child in map.values_mut() {
                strip_excluded(child, exclude);
            }
        }
        Value::Array(items) => {
            for child in items {
                strip_excluded(child, exclude);
            }
        }
        _ => {}
    }
}

fn excluded(key: &str, exclude: &[String]) -> bool {
    let name = key.strip_prefix("pidroid.app:").unwrap_or(key);
    exclude.iter().any(|e| match e.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == e,
    })
}
