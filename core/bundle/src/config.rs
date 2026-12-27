//! `build-config.json`: the build's constants, kept as data in
//! the tree so the on-device build and the host build read the same values.

use std::collections::BTreeMap;

use regex::Regex;
use serde_json::Value;

use crate::{BuildError, Tree};

pub const CONFIG_PATH: &str = "build-config.json";

#[derive(Debug)]
pub struct BuildConfig {
    /// Import specifier (`node:fs`, `fs`) to the shim's tree path; exact matches only.
    pub shims: BTreeMap<String, String>,
    /// Files whose exports are injected for free references (`Buffer`).
    pub inject: Vec<String>,
    /// `pidroid:<name>` modules and the export names of each, in order.
    pub pidroid_modules: Vec<(String, Vec<String>)>,
    /// Built-ins checked as an installed extension would be built.
    pub public_builtins: Vec<String>,
    /// The specifiers an installed extension may import besides `pidroid:*` (the import map's `virtual`).
    pub virtual_specs: Vec<String>,
    /// Path fragments that must have no bytes in an output.
    pub banned: Vec<String>,
    /// Path suffixes that must have bytes in an output.
    pub required: Vec<String>,
    /// Patterns for files treated as `sideEffects: false` (matched at the end of the module's path).
    pub no_side_effects: Vec<Regex>,
    /// Text that must be in no output.
    pub prelude_marker: String,
    /// The `browser` builds of the packages `browserBuilds` names: a module's tree path, or a package's
    /// name as a bare import, to the tree path of the file the package's browser build uses in its place.
    pub browser_builds: BTreeMap<String, String>,
    /// The text replacements made in dependencies' files.
    pub patches: Vec<Patch>,
}

fn strings(v: &Value, key: &str) -> Result<Vec<String>, BuildError> {
    let Some(list) = v.get(key).and_then(Value::as_array) else {
        return Err(bad(format!("`{key}` must be an array of strings")));
    };
    list.iter()
        .map(|s| {
            s.as_str()
                .map(str::to_string)
                .ok_or_else(|| bad(format!("`{key}` must be an array of strings")))
        })
        .collect()
}

/// Reads each package's `package.json` (top-level `node_modules` only): its `browser` file map, whose keys and
/// values are paths relative to the package, and the `browser` condition of its `"."` export for the bare import.
/// A package that is not in the tree is skipped: an on-device tree holds only the packages the agent uses.
fn browser_builds(
    tree: &Tree,
    packages: &[String],
) -> Result<BTreeMap<String, String>, BuildError> {
    let mut out = BTreeMap::new();
    for name in packages {
        let dir = format!("node_modules/{name}");
        let Some(bytes) = tree.files.get(&format!("{dir}/package.json")) else {
            continue;
        };
        let pkg: Value = serde_json::from_slice(bytes)
            .map_err(|e| bad(format!("browserBuilds: {dir}/package.json: {e}")))?;
        let path = |p: &str| -> Result<String, BuildError> {
            let p = p.strip_prefix("./").unwrap_or(p);
            if p.is_empty() || p.split('/').any(|s| s == ".." || s.is_empty()) {
                return Err(bad(format!("browserBuilds: {dir}: bad path {p:?}")));
            }
            Ok(format!("{dir}/{p}"))
        };
        let Some(map) = pkg.get("browser").and_then(Value::as_object) else {
            return Err(bad(format!(
                "browserBuilds: {dir}/package.json has no `browser` file map"
            )));
        };
        for (from, to) in map {
            let to = to
                .as_str()
                .ok_or_else(|| bad(format!("browserBuilds: {dir}: {from} must map to a path")))?;
            out.insert(path(from)?, path(to)?);
        }
        let entry = pkg
            .pointer("/exports/./browser")
            .or_else(|| pkg.pointer("/exports/browser"))
            .and_then(Value::as_str);
        if let Some(entry) = entry {
            out.insert(name.clone(), path(entry)?);
        }
    }
    Ok(out)
}

/// One text replacement in a dependency's file: `find`, which the file must hold exactly once, becomes `replace`.
#[derive(Debug, Clone)]
pub struct Patch {
    pub file: String,
    pub find: String,
    pub replace: String,
}

fn patches(v: &Value) -> Result<Vec<Patch>, BuildError> {
    let Some(list) = v.get("patches") else {
        return Ok(Vec::new());
    };
    let list = list
        .as_array()
        .ok_or_else(|| bad("`patches` must be an array".into()))?;
    list.iter()
        .map(|p| {
            let field = |key: &str| {
                p.get(key)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| bad(format!("each patch needs a string `{key}`")))
            };
            Ok(Patch {
                file: field("file")?,
                find: field("find")?,
                replace: field("replace")?,
            })
        })
        .collect()
}

fn bad(msg: String) -> BuildError {
    BuildError::Other(format!("{CONFIG_PATH}: {msg}"))
}

impl BuildConfig {
    pub fn from_tree(tree: &Tree) -> Result<BuildConfig, BuildError> {
        let bytes = tree
            .files
            .get(CONFIG_PATH)
            .ok_or_else(|| BuildError::Other(format!("{CONFIG_PATH} is missing from the tree")))?;
        let v: Value =
            serde_json::from_slice(bytes).map_err(|e| bad(format!("is not valid JSON: {e}")))?;
        let shims = v
            .get("shims")
            .and_then(Value::as_object)
            .ok_or_else(|| bad("`shims` must be an object".into()))?
            .iter()
            .map(|(k, p)| {
                p.as_str()
                    .map(|p| (k.clone(), p.to_string()))
                    .ok_or_else(|| bad(format!("shim {k} must be a path")))
            })
            .collect::<Result<_, _>>()?;
        let mut pidroid_modules = Vec::new();
        for (name, keys) in v
            .get("pidroidModules")
            .and_then(Value::as_object)
            .ok_or_else(|| bad("`pidroidModules` must be an object".into()))?
        {
            let keys = keys
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .map(|k| k.as_str().map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| {
                    bad(format!(
                        "pidroidModules.{name} must be an array of export names"
                    ))
                })?;
            pidroid_modules.push((name.clone(), keys));
        }
        let no_side_effects = strings(&v, "noSideEffects")?
            .iter()
            // The patterns are written as paths: `.` is a literal dot.
            .map(|p| {
                Regex::new(&format!("{}$", p.replace('.', "\\.")))
                    .map_err(|e| bad(format!("noSideEffects {p:?}: {e}")))
            })
            .collect::<Result<_, _>>()?;
        Ok(BuildConfig {
            shims,
            inject: strings(&v, "inject")?,
            pidroid_modules,
            public_builtins: strings(&v, "publicBuiltins")?,
            virtual_specs: strings(&v, "virtualSpecs")?,
            banned: strings(&v, "banned")?,
            required: strings(&v, "required")?,
            no_side_effects,
            prelude_marker: v
                .get("preludeMarker")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("`preludeMarker` must be a string".into()))?
                .to_string(),
            browser_builds: browser_builds(tree, &strings(&v, "browserBuilds")?)?,
            patches: patches(&v)?,
        })
    }

    pub fn module_keys(&self, module: &str) -> Option<&[String]> {
        self.pidroid_modules
            .iter()
            .find(|(m, _)| m == module)
            .map(|(_, k)| k.as_slice())
    }
}
