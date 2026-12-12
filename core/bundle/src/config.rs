//! `build-config.json`: the build's constants, which lived in `build.mjs` and `build-plugin.mjs`, now data in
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
    /// Packages whose versions stamp the API.
    pub stamped_packages: Vec<String>,
    /// Path fragments that must have no bytes in an output.
    pub banned: Vec<String>,
    /// Path suffixes that must have bytes in an output.
    pub required: Vec<String>,
    /// Patterns for files treated as `sideEffects: false` (matched at the end of the module's path).
    pub no_side_effects: Vec<Regex>,
    /// Text that must be in no output.
    pub prelude_marker: String,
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
            stamped_packages: strings(&v, "stampedPackages")?,
            banned: strings(&v, "banned")?,
            required: strings(&v, "required")?,
            no_side_effects,
            prelude_marker: v
                .get("preludeMarker")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("`preludeMarker` must be a string".into()))?
                .to_string(),
        })
    }

    pub fn module_keys(&self, module: &str) -> Option<&[String]> {
        self.pidroid_modules
            .iter()
            .find(|(m, _)| m == module)
            .map(|(_, k)| k.as_slice())
    }
}
