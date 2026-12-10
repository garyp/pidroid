//! The result contract of a device call (Phase 6 design "The result contract", B43, B46; P8,
//! P29, P32). A device host call resolves with one JSON value typed by the op's result schema,
//! or rejects with one typed [`DeviceError`]; Rust never writes text for the agent.
//!
//! [`check_reply`] runs the contract's steps 1, 2, 3 and 5 on Kotlin's raw reply: its size, its
//! JSON (an `{"error": …}` reply becomes a typed error), the excluded columns
//! ([`strip_excluded`]), and the whole value against the op's schema. Step 4 (a list's coverage,
//! entry check, `maxRows` and notes) is 6b's (P8): in 6a a list result is checked whole.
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

use super::decl::{Op, ResultDecl, Source};

/// A Kotlin error text is cut to this many characters (design "The Kotlin handler contract").
pub const MAX_DETAIL_CHARS: usize = 500;

/// Where a result schema lives, for `$ref` resolution only: `pidroid:/device/<name>`. The scheme
/// is no network or file scheme, so nothing is ever fetched from it.
const SCHEMA_BASE: &str = "pidroid:/device/";

/// The release result schemas: name (relative to `core/schema/device/`) and text.
const RELEASE_SCHEMAS: &[(&str, &str)] = &[
    (
        "shown.json",
        include_str!("../../../schema/device/shown.json"),
    ),
    (
        "notes.json",
        include_str!("../../../schema/device/notes.json"),
    ),
];

/// The test source's result schemas (P32): compiled only with test hooks.
#[cfg(feature = "test-hooks")]
const TEST_SCHEMAS: &[(&str, &str)] = &[
    (
        "test-items/list.json",
        include_str!("../../../schema/device/test-items/list.json"),
    ),
    (
        "test-items/items.json",
        include_str!("../../../schema/device/test-items/items.json"),
    ),
    (
        "test-items/entry.json",
        include_str!("../../../schema/device/test-items/entry.json"),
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

/// Kotlin's reply `raw` to `op` of `src`, checked (design "The result contract" steps 1, 2, 3
/// and 5): at most `replyBytes` (else `device_error {detail: "reply too large"}`); JSON; an
/// `{"error": …}` reply as its typed error (`"permission"` → `permission_off` for a source with
/// an Android permission, `device_error {detail: "permission"}` without one (preflight H16);
/// `"unsupported"` → `unsupported`; any other text → `device_error` with it, cut to
/// [`MAX_DETAIL_CHARS`]); `excludeColumns` dropped at any depth; then the whole value valid
/// against the op's schema (else `device_error` naming the failing schema path). Additional
/// properties and long strings pass unchanged.
pub fn check_reply(op: &Op, src: &Source, raw: &str) -> Result<Value, DeviceError> {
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
    let schema = match &op.result {
        ResultDecl::Json { schema, .. } => schema,
        ResultDecl::File { .. } => return Err(DeviceError::failed("file results are not built")),
    };
    let validator = validator(schema).map_err(|e| DeviceError::failed(&e))?;
    if let Err(e) = validator.validate(&v) {
        return Err(DeviceError::failed(&format!(
            "reply does not match {schema} at {} (value at {:?})",
            e.evaluation_path(),
            e.instance_path().as_str()
        )));
    }
    Ok(v)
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
