//! The `package-lock.json` of a resolution.

use std::collections::BTreeMap;

use deno_npm::resolution::{NpmResolutionSnapshot, ValidSerializedNpmResolutionSnapshot};
use serde_json::{json, Map, Value};

use super::registry::Registry;
use super::Wanted;

/// The dependency maps of a `package.json` that a lock repeats.
const DECLARED: [&str; 3] = ["dependencies", "optionalDependencies", "peerDependencies"];

/// What a resolution starts from.
pub(super) fn snapshot(
    _previous: &[u8],
    _wanted: &[Wanted],
) -> Option<ValidSerializedNpmResolutionSnapshot> {
    None
}

/// The lock's text.
pub(super) fn write(
    root: &Map<String, Value>,
    _wanted: &[Wanted],
    _shared: &BTreeMap<String, String>,
    _snapshot: &NpmResolutionSnapshot,
    _registry: &Registry,
) -> Result<String, String> {
    let mut own = Map::new();
    for field in ["name", "version"].into_iter().chain(DECLARED) {
        if let Some(value) = root.get(field) {
            own.insert(field.into(), value.clone());
        }
    }
    let mut lock = Map::new();
    for field in ["name", "version"] {
        if let Some(value) = root.get(field) {
            lock.insert(field.into(), value.clone());
        }
    }
    lock.insert("lockfileVersion".into(), 3.into());
    lock.insert("requires".into(), true.into());
    lock.insert("packages".into(), json!({"": own}));
    serde_json::to_string_pretty(&lock).map_err(|e| e.to_string())
}
