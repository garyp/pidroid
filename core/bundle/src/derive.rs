//! What the Rust side needs from the tree without bundling ([`derive_static`]): the built-ins' directories and
//! tool views, providers and secrets, the extensions that are not directories, and the stamped packages' versions. It only reads JSON from
//! the tree, so it needs no Rolldown and runs in pidroid-core on the phone (the tree's `package.json` files are
//! part of every build's inputs).

use std::collections::{BTreeMap, BTreeSet};

use crate::{BuildError, StaticDerived, Tree, BUILTIN_ROOTS};

const CONFIG_PATH: &str = "build-config.json";

/// What the Rust side needs from the tree without bundling: each built-in's name, version, tool views, providers and secrets,
/// the other extensions the runtime installs (`build-config.json` `otherExtensions`), and the stamped
/// packages' versions. Each built-in's directory name equals its `package.json` `name`, and it
/// has a `version`, or this fails naming the directory. (The extension's own name, and the views' components
/// against the catalog, are checked where code runs: `describeDerived` and the smoke step.)
pub fn derive_static(tree: &Tree) -> Result<StaticDerived, BuildError> {
    let config_bad = |m: String| BuildError::Other(format!("{CONFIG_PATH}: {m}"));
    let config: serde_json::Value = serde_json::from_slice(
        tree.files
            .get(CONFIG_PATH)
            .ok_or_else(|| BuildError::Other(format!("{CONFIG_PATH} is missing from the tree")))?,
    )
    .map_err(|e| config_bad(format!("is not valid JSON: {e}")))?;
    let strings = |key: &str| -> Result<Vec<String>, BuildError> {
        config
            .get(key)
            .and_then(|v| v.as_array())
            .and_then(|a| {
                a.iter()
                    .map(|s| s.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| config_bad(format!("`{key}` must be an array of strings")))
    };
    let stamped_packages = strings("stampedPackages")?;
    let mut other_extensions = BTreeMap::new();
    for (name, tools) in config
        .get("otherExtensions")
        .and_then(|v| v.as_object())
        .ok_or_else(|| config_bad("`otherExtensions` must be an object".into()))?
    {
        let tools = tools
            .as_array()
            .and_then(|a| {
                a.iter()
                    .map(|t| t.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| {
                config_bad(format!(
                    "otherExtensions.{name} must be an array of tool names"
                ))
            })?;
        other_extensions.insert(name.clone(), tools);
    }

    // Each built-in's directory name and the root that holds it.
    let mut dirs: BTreeMap<&str, &str> = BTreeMap::new();
    let mut errors = Vec::new();
    for root in BUILTIN_ROOTS {
        let found: BTreeSet<&str> = tree
            .files
            .keys()
            .filter_map(|p| p.strip_prefix(root)?.strip_prefix('/'))
            .filter_map(|r| r.split_once('/').map(|(dir, _)| dir))
            .collect();
        for dir in found {
            if let Some(other) = dirs.insert(dir, root) {
                errors.push(format!(
                    "built-in {dir}: it has a directory in both {other} and {root}"
                ));
            }
        }
    }
    let mut views = serde_json::Map::new();
    let mut providers = serde_json::Map::new();
    let mut secrets = serde_json::Map::new();
    let mut renamed_tools = std::collections::BTreeMap::new();
    let mut asker_names = std::collections::BTreeMap::new();
    for (dir, root) in &dirs {
        let path = format!("{root}/{dir}/package.json");
        let pkg: Option<serde_json::Value> = match tree.files.get(&path) {
            None => None,
            Some(b) => Some(
                serde_json::from_slice(b)
                    .map_err(|e| BuildError::Other(format!("{path} is not valid JSON: {e}")))?,
            ),
        };
        let name = pkg
            .as_ref()
            .and_then(|p| p.get("name"))
            .and_then(|n| n.as_str());
        let version = pkg
            .as_ref()
            .and_then(|p| p.get("version"))
            .and_then(|v| v.as_str());
        if name != Some(dir) {
            let shown = name.map_or("undefined".to_string(), |n| format!("{n:?}"));
            errors.push(format!(
                "built-in {dir}: package.json name is {shown}, not \"{dir}\""
            ));
        }
        let Some(version) = version else {
            errors.push(format!("built-in {dir}: package.json has no version"));
            continue;
        };
        if other_extensions.contains_key(*dir) {
            errors.push(format!(
                "built-in {dir}: the name is also in {CONFIG_PATH} otherExtensions"
            ));
        }
        if let (Some(name), Some(v)) = (
            name,
            pkg.as_ref().and_then(|p| p.pointer("/pidroid/toolViews")),
        ) {
            views.insert(format!("{name}@{version}"), v.clone());
        }
        if let (Some(name), Some(v)) = (
            name,
            pkg.as_ref()
                .and_then(|p| p.pointer("/pidroid/askerName"))
                .and_then(|v| v.as_str()),
        ) {
            asker_names.insert(name.to_owned(), v.to_owned());
        }
        if let (Some(name), Some(v)) = (
            name,
            pkg.as_ref().and_then(|p| p.pointer("/pidroid/providers")),
        ) {
            providers.insert(format!("{name}@{version}"), v.clone());
        }
        if let (Some(name), Some(v)) = (
            name,
            pkg.as_ref().and_then(|p| p.pointer("/pidroid/secrets")),
        ) {
            secrets.insert(format!("{name}@{version}"), v.clone());
        }
        if let Some(renamed) = pkg
            .as_ref()
            .and_then(|p| p.pointer("/pidroid/renamedTools"))
        {
            type Names = std::collections::BTreeMap<String, String>;
            match serde_json::from_value::<Names>(renamed.clone()) {
                Ok(renamed) => renamed_tools.extend(renamed),
                Err(e) => errors.push(format!(
                    "built-in {dir}: pidroid.renamedTools is not an object of names: {e}"
                )),
            }
        }
    }
    if !errors.is_empty() {
        return Err(BuildError::Other(format!(
            "built-in names disagree:\n{}",
            errors.join("\n")
        )));
    }
    let mut versions = Vec::new();
    for p in &stamped_packages {
        let path = format!("node_modules/{p}/package.json");
        let bytes = tree.files.get(&path).ok_or_else(|| {
            BuildError::Other(format!("{path} is not in the tree (a stamped package)"))
        })?;
        let v: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|e| BuildError::Other(format!("{path} is not valid JSON: {e}")))?;
        let version = v
            .get("version")
            .and_then(|v| v.as_str())
            .ok_or_else(|| BuildError::Other(format!("{path} has no version")))?;
        versions.push(format!("{p}@{version}"));
    }
    Ok(StaticDerived {
        builtin_dirs: dirs.keys().map(|d| d.to_string()).collect(),
        other_extensions,
        tool_views: serde_json::Value::Object(views),
        providers: serde_json::Value::Object(providers),
        secrets: serde_json::Value::Object(secrets),
        renamed_tools,
        asker_names,
        versions,
    })
}
