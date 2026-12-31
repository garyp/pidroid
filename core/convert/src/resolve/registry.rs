//! `deno_npm`'s registry over what the core sent: documents, stored packages and the shared
//! packages the app provides. A name it has nothing of is noted as missing.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use deno_npm::registry::{
    NpmPackageInfo, NpmPackageVersionInfo, NpmRegistryApi, NpmRegistryPackageInfoLoadError,
};
use deno_semver::package::{PackageName, PackageNv};
use deno_semver::Version;
use serde_json::{json, Map, Value};

use super::shown;

/// The registry whose canonical tarball addresses a stored package is given.
const REGISTRY: &str = "https://registry.npmjs.org";

/// The fields of a stored `package.json` that resolution and the lock read.
const STORED_FIELDS: [&str; 8] = [
    "dependencies",
    "optionalDependencies",
    "peerDependencies",
    "peerDependenciesMeta",
    "os",
    "cpu",
    "bundleDependencies",
    "bundledDependencies",
];

/// What the registry said of one version that `deno_npm` keeps no trace of.
#[derive(Default)]
pub(super) struct Registry {
    documents: HashMap<String, Arc<NpmPackageInfo>>,
    /// The versions that carry copies of other packages inside them.
    bundling: HashSet<(String, String)>,
    /// The stored packages' versions, by name, until a document of the name is asked for.
    stored: HashMap<String, BTreeMap<Version, Value>>,
    not_found: HashSet<String>,
    /// The integrities of the packages on the phone.
    held: HashSet<String>,
    /// The integrity each document lists for each of its versions.
    listed: HashMap<String, Vec<(Version, String)>>,
    merged: RefCell<HashMap<String, Arc<NpmPackageInfo>>>,
    missing: RefCell<BTreeSet<String>>,
    asked_not_found: RefCell<BTreeSet<String>>,
}

/// Whether `value`, a version's entry, says it carries packages inside it.
fn bundled(value: &Value) -> bool {
    ["bundleDependencies", "bundledDependencies"]
        .iter()
        .any(|field| match value.get(field) {
            Some(Value::Bool(all)) => *all,
            Some(Value::Array(names)) => !names.is_empty(),
            _ => false,
        })
}

/// Whether a `^` range takes both.
fn compatible(a: &Version, b: &Version) -> bool {
    a.major == b.major && (a.major > 0 || a.minor == b.minor)
}

fn unreadable(name: &str) -> String {
    format!("npm's listing of {} cannot be read.", shown(name))
}

impl Registry {
    /// Takes the registry's document of `name`, keeping what it parses to.
    pub(super) fn document(&mut self, name: &str, body: &[u8]) -> Result<(), String> {
        let value: Value = serde_json::from_slice(body).map_err(|_| unreadable(name))?;
        if let Some(versions) = value.get("versions").and_then(Value::as_object) {
            for (version, entry) in versions {
                if bundled(entry) {
                    self.bundling.insert((name.to_string(), version.clone()));
                }
                let integrity = entry.pointer("/dist/integrity").and_then(Value::as_str);
                if let (Some(integrity), Ok(version)) =
                    (integrity, Version::parse_from_npm(version))
                {
                    self.listed
                        .entry(name.to_string())
                        .or_default()
                        .push((version, integrity.to_string()));
                }
            }
        }
        let info: NpmPackageInfo = serde_json::from_value(value).map_err(|_| unreadable(name))?;
        if info.name.as_str() != name {
            return Err(unreadable(name));
        }
        self.documents.insert(name.to_string(), Arc::new(info));
        Ok(())
    }

    /// Takes the integrity of a package on the phone.
    pub(super) fn held(&mut self, integrity: String) {
        self.held.insert(integrity);
    }

    /// The versions a document lists that are on the phone, by name. A prerelease is left out: a
    /// range takes none it does not name. So is one compatible with a `locked` version of its
    /// name, which is not to move for it.
    pub(super) fn on_phone(
        &self,
        locked: &[&PackageNv],
    ) -> HashMap<PackageName, Vec<NpmPackageVersionInfo>> {
        let mut out: HashMap<PackageName, Vec<NpmPackageVersionInfo>> = HashMap::new();
        for (name, versions) in &self.listed {
            let Some(info) = self.documents.get(name) else {
                continue;
            };
            let here = versions
                .iter()
                .filter(|(version, integrity)| {
                    version.pre.is_empty()
                        && self.held.contains(integrity)
                        && !locked.iter().any(|nv| {
                            nv.name.as_str() == name
                                && nv.version != *version
                                && compatible(&nv.version, version)
                        })
                })
                .filter_map(|(version, _)| info.versions.get(version));
            for version in here {
                out.entry(name.as_str().into())
                    .or_default()
                    .push(version.clone());
            }
        }
        out
    }

    pub(super) fn not_found(&mut self, name: String) {
        self.not_found.insert(name);
    }

    /// Takes the `package.json` of a package on the phone. One that does not say what it is is
    /// left out.
    pub(super) fn stored(&mut self, integrity: &str, package_json: &[u8]) {
        let Ok(Value::Object(manifest)) = serde_json::from_slice(package_json) else {
            return;
        };
        let text = |key: &str| manifest.get(key).and_then(Value::as_str);
        let (Some(name), Some(version)) = (text("name"), text("version")) else {
            return;
        };
        let Ok(parsed) = Version::parse_from_npm(version) else {
            return;
        };
        let base = name.rsplit('/').next().unwrap_or(name);
        let mut entry = Map::new();
        entry.insert("version".into(), version.into());
        for field in STORED_FIELDS {
            if let Some(value) = manifest.get(field) {
                entry.insert(field.into(), value.clone());
            }
        }
        let scripts = manifest.get("scripts");
        let installs = ["preinstall", "install", "postinstall"]
            .iter()
            .any(|s| scripts.and_then(|all| all.get(s)).is_some());
        if installs {
            entry.insert("hasInstallScript".into(), true.into());
        }
        entry.insert(
            "dist".into(),
            json!({
                "integrity": integrity,
                "tarball": format!("{REGISTRY}/{name}/-/{base}-{version}.tgz"),
            }),
        );
        self.stored
            .entry(name.to_string())
            .or_default()
            .insert(parsed, Value::Object(entry));
    }

    /// Takes a package the app provides: a document of its running version alone.
    pub(super) fn shared(&mut self, name: &str, version: &str) -> Result<(), String> {
        let document = json!({
            "name": name,
            "dist-tags": {"latest": version},
            "versions": {version: {"version": version}},
        });
        self.stored.remove(name);
        let info = serde_json::from_value(document).map_err(|_| unreadable(name))?;
        self.documents.insert(name.to_string(), Arc::new(info));
        Ok(())
    }

    /// The document of `name`: the registry's where there is one, else one made of the stored
    /// packages.
    pub(super) fn info(&self, name: &str) -> Option<Arc<NpmPackageInfo>> {
        if let Some(info) = self.documents.get(name) {
            return Some(info.clone());
        }
        if let Some(info) = self.merged.borrow().get(name) {
            return Some(info.clone());
        }
        let versions = self.stored.get(name)?;
        let latest = versions.keys().next_back()?.to_string();
        let versions: Map<String, Value> = versions
            .iter()
            .map(|(version, entry)| (version.to_string(), entry.clone()))
            .collect();
        let document = json!({
            "name": name,
            "dist-tags": {"latest": latest},
            "versions": versions,
        });
        // A stored `package.json` with a field of another shape makes the name one to ask for.
        let info: Arc<NpmPackageInfo> = Arc::new(serde_json::from_value(document).ok()?);
        self.merged
            .borrow_mut()
            .insert(name.to_string(), info.clone());
        Some(info)
    }

    pub(super) fn is_not_found(&self, name: &str) -> bool {
        self.not_found.contains(name)
    }

    pub(super) fn take_missing(&self) -> BTreeSet<String> {
        self.missing.take()
    }

    /// A name resolution asked for that the registry does not have.
    pub(super) fn first_not_found(&self) -> Option<String> {
        self.asked_not_found.borrow().first().cloned()
    }

    /// Whether this version carries copies of other packages.
    pub(super) fn bundles(&self, name: &str, version: &str) -> bool {
        if self
            .bundling
            .contains(&(name.to_string(), version.to_string()))
        {
            return true;
        }
        let parsed = Version::parse_from_npm(version).ok();
        !self.documents.contains_key(name)
            && parsed
                .and_then(|v| self.stored.get(name)?.get(&v))
                .is_some_and(bundled)
    }
}

#[async_trait::async_trait(?Send)]
impl NpmRegistryApi for Registry {
    async fn package_info(
        &self,
        name: &str,
    ) -> Result<Arc<NpmPackageInfo>, NpmRegistryPackageInfoLoadError> {
        if let Some(info) = self.info(name) {
            return Ok(info);
        }
        if self.not_found.contains(name) {
            self.asked_not_found.borrow_mut().insert(name.to_string());
        } else {
            self.missing.borrow_mut().insert(name.to_string());
        }
        Err(NpmRegistryPackageInfoLoadError::PackageNotExists {
            package_name: name.to_string(),
        })
    }
}
