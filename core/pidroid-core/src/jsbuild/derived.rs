//! What the build derives for the core: the built-in registry, the import
//! map and API stamp, the tool views and the built-in skills come from the build of the tree itself, not from files
//! `build.mjs` wrote when the APK was built, so an on-phone edit to the JavaScript cannot drift from what Rust believes.
//!
//! - The runtime evaluates `describeDerived()` (`runtime-js/src/derived.ts`, pure) on the compiled bundle: the built-ins
//!   and their tools, the export names an installed extension may import, the built-in skills' files and the catalogs'
//!   digests ([`JsDerived`]).
//! - Rust reads the rest from the tree ([`pidroid_bundle::derive_static`]): the tool views from each built-in's
//!   `package.json`, the stamped packages' versions and the extensions that are not directories.
//! - [`Derived::compute`] is the only reader of both. It checks what it can (the built-ins are exactly the directories,
//!   each tool view with [`crate::a2ui::check_tool_view`], the skills' names and paths, and the catalogs, which only a new
//!   APK may change) and fails with text written for whoever edited the tree.
//! - The result is stored in the build's cache entry (`derived.json`, covered by its hash check) and set in the
//!   [`DerivedRegistry`] before the extensions load, on every boot.

use crate::ext::ExtSecretDecl;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};

use pidroid_bundle::StaticDerived;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::ext::ExtProviderDecl;
use crate::ui::api::types::UiToolView;

/// The refusal for an edit that changes an A2UI catalog: the app draws those components, so only a new APK can.
pub const CATALOG_REFUSAL: &str = "This edit changes the A2UI component catalog, which needs a new version of PiDroid (the app draws those components).";

/// The basic catalog the app was built with (`runtime-js/dist/a2ui-catalog.json`, written by `npm run build`).
const EMBEDDED_BASIC_CATALOG: &str = include_str!("../../../../runtime-js/dist/a2ui-catalog.json");
/// The charts catalog the app was built with (`runtime-js/dist/a2ui-charts-catalog.json`).
const EMBEDDED_CHARTS_CATALOG: &str =
    include_str!("../../../../runtime-js/dist/a2ui-charts-catalog.json");

/// Most built-in skills, files per skill and bytes of all skill files a build may carry.
const MAX_SKILLS: usize = 16;
const MAX_SKILL_FILES: usize = 64;
const MAX_SKILL_BYTES: usize = 8 * 1024 * 1024;

/// `describeDerived()`'s answer, as the runtime gives it (`runtime-js/src/derived.ts`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct JsDerived {
    /// Each built-in directory's extension and its tools.
    pub builtins: BTreeMap<String, Vec<String>>,
    #[serde(rename = "importMap")]
    pub import_map: ImportMap,
    pub skills: Vec<SkillFiles>,
    pub catalogs: JsCatalogs,
}

/// SHA-256 (hex) of each A2UI catalog's canonical JSON ([`canonical_json`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct JsCatalogs {
    pub basic: String,
    pub charts: String,
}

/// The export names an installed extension may import, by spec.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ImportMap {
    /// The bundle's own packages (`virtualModules`).
    #[serde(rename = "virtual")]
    pub specs: BTreeMap<String, Vec<String>>,
    /// `pidroid:<module>`'s keys.
    pub pidroid: BTreeMap<String, Vec<String>>,
    /// The specs only an extension's tests import, in the sandbox.
    #[serde(default)]
    pub test: BTreeMap<String, Vec<String>>,
}

/// One built-in skill: `files` are written to `/resources/skills/<name>/<path>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct SkillFiles {
    pub name: String,
    pub description: String,
    pub files: BTreeMap<String, String>,
}

/// Everything the core derives from a build.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Derived {
    /// Every extension the runtime installs, with its tools: the built-ins (one per directory under `src/builtins` and `src/core`) and
    /// the others `build-config.json` lists (`approval-results`, `fit-images`, `image-budget`, `ext-run`, `tool-search`, `debug-tools`).
    pub builtins: BTreeMap<String, Vec<String>>,
    pub import_map: ImportMap,
    /// The bundled packages' versions and a hash of the import map. An installed version whose tests passed under another
    /// stamp is tested again.
    pub api_stamp: String,
    /// `{"<ext>@<ver>": {"<tool>": view}}`, each view checked.
    pub tool_views: Value,
    /// Each built-in's `pidroid.providers`, by built-in name, checked as an installed extension's are.
    /// A built-in that declares none has no entry.
    pub providers: BTreeMap<String, Vec<ExtProviderDecl>>,
    /// Each built-in's `pidroid.secrets`, the same way. Built-ins that declare one name declare one destination.
    #[serde(default)]
    pub secrets: BTreeMap<String, Vec<ExtSecretDecl>>,
    pub skills: Vec<SkillFiles>,
    /// The built-ins' `pidroid.renamedTools`: a tool's former name to its current one.
    #[serde(default)]
    pub renamed_tools: BTreeMap<String, String>,
    /// The built-ins' `pidroid.askerName`, by built-in name: who a dialog's header says asks.
    #[serde(default)]
    pub asker_names: BTreeMap<String, String>,
}

/// Why a build's derived facts were refused. The text is shown to whoever edited the tree.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DerivedError {
    /// The A2UI catalog changed ([`CATALOG_REFUSAL`]).
    #[error("{0}")]
    Catalog(String),
    #[error("{0}")]
    Invalid(String),
}

/// The static facts of the base archive `tgz` (a gzip tar of a build's tree): only the files
/// [`pidroid_bundle::derive_static`] reads (`build-config.json` and the `package.json` files) are loaded.
pub(crate) fn derive_archive(tgz: &[u8]) -> Result<pidroid_bundle::StaticDerived, String> {
    use std::io::Read;
    let mut files = BTreeMap::new();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        if path == "build-config.json" || path.ends_with("/package.json") {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            files.insert(path, bytes);
        }
    }
    pidroid_bundle::derive_static(&pidroid_bundle::Tree { files }).map_err(|e| e.to_string())
}

/// `ImportMap` names that can be bindings in a generated `export const { … }`.
fn is_identifier(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_' || c == b'$')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
}

/// `value` as compact JSON with every object's keys sorted, numbers as JavaScript prints them: the text
/// `canonicalJson` (`runtime-js/src/derived.ts`) gives the same data, so both sides digest the same bytes.
pub fn canonical_json(value: &Value) -> String {
    fn number(n: &serde_json::Number) -> String {
        if let Some(i) = n.as_i64() {
            return i.to_string();
        }
        if let Some(u) = n.as_u64() {
            return u.to_string();
        }
        let f = n.as_f64().unwrap_or(0.0);
        if f == 0.0 {
            return "0".into();
        }
        if f.fract() == 0.0 && f.abs() < 1e21 {
            return format!("{f:.0}");
        }
        let text = serde_json::to_string(&f).unwrap_or_else(|_| "null".into());
        // ryu writes `1.5e300`; JavaScript writes `1.5e+300`.
        match text.split_once('e') {
            Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
            _ => text,
        }
    }
    fn write(v: &Value, out: &mut String) {
        match v {
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(x, out);
                }
                out.push(']');
            }
            Value::Object(o) => {
                let mut keys: Vec<&String> = o.keys().collect();
                // JavaScript sorts keys by UTF-16 code units.
                keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                out.push('{');
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::String((*k).clone()).to_string());
                    out.push(':');
                    write(&o[*k], out);
                }
                out.push('}');
            }
            Value::Number(n) => out.push_str(&number(n)),
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(value, &mut out);
    out
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The digest of an embedded catalog document.
fn embedded_digest(text: &str) -> String {
    let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    sha256_hex(&canonical_json(&value))
}

/// Fails with [`CATALOG_REFUSAL`] unless both catalogs the runtime has are the ones this app was built with: the
/// app draws those components, so an edit that changes them needs a new version of PiDroid.
pub fn check_catalogs(js: &JsDerived) -> Result<(), String> {
    if js.catalogs.basic == embedded_digest(EMBEDDED_BASIC_CATALOG)
        && js.catalogs.charts == embedded_digest(EMBEDDED_CHARTS_CATALOG)
    {
        Ok(())
    } else {
        Err(CATALOG_REFUSAL.to_owned())
    }
}

/// The catalogs' digests this app was built with: what [`check_catalogs`] compares with.
pub fn embedded_catalogs() -> JsCatalogs {
    JsCatalogs {
        basic: embedded_digest(EMBEDDED_BASIC_CATALOG),
        charts: embedded_digest(EMBEDDED_CHARTS_CATALOG),
    }
}

/// A skill name as `scripts/resources.mjs` accepted one: lowercase words joined by single hyphens, at most 64 characters.
fn skill_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|w| {
            !w.is_empty()
                && w.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// A skill file's path: relative, `/`-separated, no empty, `.` or `..` segment, no backslash or NUL.
fn skill_path_ok(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

impl Derived {
    /// The derived facts of one build: `js` is what the runtime said, `stat` what the tree says. The first problem found
    /// is returned, in text for whoever edited the tree.
    pub fn compute(js: JsDerived, stat: StaticDerived) -> Result<Derived, DerivedError> {
        let invalid = |m: String| DerivedError::Invalid(m);
        check_catalogs(&js).map_err(DerivedError::Catalog)?;

        // The built-ins: exactly the directories under `src/builtins` and `src/core`.
        let listed: Vec<&String> = js.builtins.keys().collect();
        let missing: Vec<&String> = stat
            .builtin_dirs
            .iter()
            .filter(|d| !js.builtins.contains_key(*d))
            .collect();
        let unknown: Vec<&&String> = listed
            .iter()
            .filter(|n| !stat.builtin_dirs.contains(n))
            .collect();
        if !missing.is_empty() || !unknown.is_empty() {
            let mut lines = Vec::new();
            for d in missing {
                lines.push(format!(
                    "the directory {d} (under src/builtins or src/core) is not listed in the built-ins of src/derived.ts (add it there, or delete the directory)"
                ));
            }
            for n in unknown {
                lines.push(format!(
                    "src/derived.ts lists the built-in {n}, but there is no {n} directory under src/builtins or src/core"
                ));
            }
            return Err(invalid(format!(
                "built-ins disagree:\n{}",
                lines.join("\n")
            )));
        }
        let mut builtins = js.builtins.clone();
        for (name, tools) in &stat.other_extensions {
            if builtins.insert(name.clone(), tools.clone()).is_some() {
                return Err(invalid(format!(
                    "built-in {name} is also an `otherExtensions` name in build-config.json"
                )));
            }
        }

        // The import map: only names that can be bindings.
        let mut import_map = js.import_map;
        for names in import_map
            .specs
            .values_mut()
            .chain(import_map.pidroid.values_mut())
            .chain(import_map.test.values_mut())
        {
            names.retain(|n| is_identifier(n) && n != "default");
        }
        let map_hash = {
            let text = serde_json::to_string(&import_map)
                .map_err(|e| invalid(format!("the import map cannot be written: {e}")))?;
            sha256_hex(&text)[..12].to_owned()
        };
        let api_stamp = format!("{} map:{map_hash}", stat.versions.join(" "));

        // The tool views: each checked as an installed extension's are (the catalog check of `components` is the
        // smoke step's).
        let Value::Object(by_ext) = &stat.tool_views else {
            return Err(invalid("the tool views are not an object".into()));
        };
        for (key, views) in by_ext {
            let Value::Object(views) = views else {
                return Err(invalid(format!(
                    "built-in {key}: toolViews is not an object"
                )));
            };
            for (tool, view) in views {
                crate::a2ui::check_tool_view(view).map_err(|e| {
                    invalid(format!("built-in {key} tool {tool}: invalid view: {e}"))
                })?;
            }
        }

        // The providers: each built-in's declarations, checked as an installed extension's are.
        let Value::Object(by_ext) = &stat.providers else {
            return Err(invalid("the built-in providers are not an object".into()));
        };
        let mut providers = BTreeMap::new();
        for (key, decls) in by_ext {
            let decls = crate::ext::parse_providers(decls)
                .map_err(|e| invalid(format!("built-in {key}: {e}")))?;
            let name = key.rsplit_once('@').map_or(key.as_str(), |(n, _)| n);
            providers.insert(name.to_owned(), decls);
        }

        let secrets = crate::ext::secrets::builtin_declarations(&stat.secrets).map_err(invalid)?;

        // The skills.
        if js.skills.len() > MAX_SKILLS {
            return Err(invalid(format!(
                "{} built-in skills; at most {MAX_SKILLS}",
                js.skills.len()
            )));
        }
        let mut total = 0usize;
        let mut names = std::collections::BTreeSet::new();
        for skill in &js.skills {
            if !skill_name_ok(&skill.name) {
                return Err(invalid(format!(
                    "built-in skill {:?}: not a valid skill name",
                    skill.name
                )));
            }
            if !names.insert(&skill.name) {
                return Err(invalid(format!(
                    "two built-in skills are named {:?}",
                    skill.name
                )));
            }
            if skill.files.len() > MAX_SKILL_FILES {
                return Err(invalid(format!(
                    "built-in skill {}: {} files; at most {MAX_SKILL_FILES}",
                    skill.name,
                    skill.files.len()
                )));
            }
            if !skill.files.contains_key("SKILL.md") {
                return Err(invalid(format!(
                    "built-in skill {} has no SKILL.md",
                    skill.name
                )));
            }
            for (path, text) in &skill.files {
                if !skill_path_ok(path) {
                    return Err(invalid(format!(
                        "built-in skill {}: {path:?} is not a relative file path",
                        skill.name
                    )));
                }
                total += text.len();
            }
        }
        if total > MAX_SKILL_BYTES {
            return Err(invalid(format!(
                "the built-in skills' files are {total} bytes; at most {MAX_SKILL_BYTES}"
            )));
        }

        Ok(Derived {
            builtins,
            import_map,
            api_stamp,
            tool_views: stat.tool_views,
            renamed_tools: stat.renamed_tools,
            asker_names: stat.asker_names,
            providers,
            secrets,
            skills: js.skills,
        })
    }

    /// The built-ins' tool views as the UI lists them, by extension then tool.
    pub fn tool_view_list(&self) -> Vec<UiToolView> {
        crate::a2ui::tool_views_of(&self.tool_views).unwrap_or_else(|e| {
            log::error!(target: "pidroid::a2ui", "tool views: {e}");
            Vec::new()
        })
    }
}

/// Where the core keeps the build's [`Derived`]: set before extensions load on every boot (from the cache entry on a
/// hit), read by the reserved-name check, the import map, the API stamp and the tool views. Cloning shares it.
#[derive(Clone, Default)]
pub struct DerivedRegistry(Arc<RwLock<Option<Arc<Derived>>>>);

impl DerivedRegistry {
    pub fn new(derived: Derived) -> Self {
        Self(Arc::new(RwLock::new(Some(Arc::new(derived)))))
    }

    /// The derived facts of the build that is running (empty until the first boot sets them: then every name is
    /// reserved, no import resolves and every installed version is stale).
    ///
    /// In a test build, the process's [`global`](Self::global) registry read before any boot has set it answers with
    /// the real base's facts, the ones the first boot would set. They take a base build, a compile and a describe
    /// (several seconds unoptimized), so only a read pays for them, never a [`set`](Self::set): nextest runs each
    /// test in a process of its own, and most tests boot an agent, which sets the registry before reading it.
    pub fn current(&self) -> Arc<Derived> {
        if let Some(derived) = self.0.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return derived.clone();
        }
        #[cfg(all(feature = "test-hooks", feature = "convert-child"))]
        if Arc::ptr_eq(&self.0, &Self::global().0) {
            if let Some(base) = super::test_support::base_derived() {
                // A boot that set the registry meanwhile wins.
                return self
                    .0
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert(base)
                    .clone();
            }
        }
        static UNSET: OnceLock<Arc<Derived>> = OnceLock::new();
        UNSET.get_or_init(Default::default).clone()
    }

    pub fn set(&self, derived: Arc<Derived>) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Some(derived);
    }

    /// The registry of this process, which the agent sets at every boot. (One per process: the build is the app's.)
    pub fn global() -> &'static DerivedRegistry {
        static GLOBAL: OnceLock<DerivedRegistry> = OnceLock::new();
        GLOBAL.get_or_init(DerivedRegistry::default)
    }
}

/// The current build's derived facts ([`DerivedRegistry::global`]).
pub fn current() -> Arc<Derived> {
    DerivedRegistry::global().current()
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    /// A `describeDerived()` answer with the catalogs this app was built with.
    pub fn js() -> JsDerived {
        JsDerived {
            builtins: BTreeMap::from([
                ("alpha".to_owned(), vec!["look".to_owned()]),
                ("beta".to_owned(), vec![]),
            ]),
            import_map: ImportMap {
                specs: BTreeMap::from([(
                    "@x/y".to_owned(),
                    vec!["a".into(), "b".into(), "default".into(), "not an id".into()],
                )]),
                pidroid: BTreeMap::from([("surface".to_owned(), vec!["ext".to_owned()])]),
                test: BTreeMap::from([("vitest".to_owned(), vec!["it".to_owned()])]),
            },
            skills: vec![SkillFiles {
                name: "demo".into(),
                description: "d".into(),
                files: BTreeMap::from([(
                    "SKILL.md".to_owned(),
                    "---\nname: demo\n---\n".to_owned(),
                )]),
            }],
            catalogs: embedded_catalogs(),
        }
    }

    /// What the tree says: the two directories, a view for `alpha`, one package.
    pub fn stat() -> StaticDerived {
        StaticDerived {
            renamed_tools: BTreeMap::new(),
            asker_names: BTreeMap::new(),
            builtin_dirs: vec!["alpha".into(), "beta".into()],
            other_extensions: BTreeMap::from([(
                "tool-search".to_owned(),
                vec!["tool_search".to_owned()],
            )]),
            tool_views: serde_json::json!({
                "alpha@1.0.0": { "look": { "displayName": "Look", "icon": "search", "summary": "{args.q}" } }
            }),
            providers: serde_json::json!({}),
            secrets: serde_json::json!({}),
            versions: vec!["@x/y@1.2.3".into()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{js, stat};
    use super::*;
    use serde_json::json;

    #[test]
    fn compute_merges_the_runtime_and_the_tree() {
        let d = Derived::compute(js(), stat()).unwrap();
        assert_eq!(
            d.builtins.keys().map(String::as_str).collect::<Vec<_>>(),
            ["alpha", "beta", "tool-search"]
        );
        assert_eq!(d.builtins["alpha"], ["look"]);
        assert_eq!(d.builtins["tool-search"], ["tool_search"]);
        // Only names that can be bindings stay.
        assert_eq!(d.import_map.specs["@x/y"], ["a", "b"]);
        assert!(
            d.api_stamp.starts_with("@x/y@1.2.3 map:"),
            "{}",
            d.api_stamp
        );
        assert_eq!(d.api_stamp.len(), "@x/y@1.2.3 map:".len() + 12);
        assert_eq!(d.tool_view_list().len(), 1);
        assert_eq!(d.skills[0].name, "demo");
    }

    #[test]
    fn registry_follows_the_build() {
        let before = Derived::compute(js(), stat()).unwrap();
        let mut with_tool = js();
        with_tool
            .builtins
            .get_mut("alpha")
            .unwrap()
            .push("look_again".into());
        let after = Derived::compute(with_tool, stat()).unwrap();
        let registry = DerivedRegistry::default();
        // Nothing set: every name is reserved (fail closed).
        assert!(registry.current().builtins.is_empty());
        registry.set(Arc::new(before));
        assert_eq!(registry.current().builtins["alpha"], ["look"]);
        registry.set(Arc::new(after));
        assert_eq!(registry.current().builtins["alpha"], ["look", "look_again"]);
        // A clone shares it.
        assert_eq!(
            registry.clone().current().builtins["alpha"],
            ["look", "look_again"]
        );
    }

    #[test]
    fn import_map_and_stamp_follow_the_build() {
        let base = Derived::compute(js(), stat()).unwrap();
        // The same build gives the same stamp.
        assert_eq!(
            base.api_stamp,
            Derived::compute(js(), stat()).unwrap().api_stamp
        );
        // A changed export list changes it (what makes an installed extension's tests run again).
        let mut more = js();
        more.import_map
            .specs
            .get_mut("@x/y")
            .unwrap()
            .push("c".into());
        assert_ne!(
            base.api_stamp,
            Derived::compute(more, stat()).unwrap().api_stamp
        );
        // So does a changed package version, with the same map.
        let mut newer = stat();
        newer.versions = vec!["@x/y@1.2.4".into()];
        let newer = Derived::compute(js(), newer).unwrap();
        assert_ne!(base.api_stamp, newer.api_stamp);
        assert!(newer.api_stamp.starts_with("@x/y@1.2.4 map:"));
        // A name that cannot be a binding is not part of the map.
        let mut junk = js();
        junk.import_map
            .specs
            .get_mut("@x/y")
            .unwrap()
            .push("also not".into());
        assert_eq!(
            base.api_stamp,
            Derived::compute(junk, stat()).unwrap().api_stamp
        );
    }

    #[test]
    fn tool_view_checks_run_on_derived() {
        let mut s = stat();
        s.tool_views["alpha@1.0.0"]["look"]["icon"] = json!("rocket");
        let e = Derived::compute(js(), s).unwrap_err().to_string();
        assert!(
            e.contains("alpha@1.0.0 tool look") && e.contains("icon"),
            "{e}"
        );
        let mut s = stat();
        s.tool_views["alpha@1.0.0"]["look"]["summary"] = json!("{nope}");
        assert!(Derived::compute(js(), s)
            .unwrap_err()
            .to_string()
            .contains("summary"));
        let mut s = stat();
        s.tool_views["alpha@1.0.0"]["look"]["components"] =
            json!([{ "id": "a", "component": "Text" }]);
        assert!(Derived::compute(js(), s)
            .unwrap_err()
            .to_string()
            .contains("components"));
    }

    #[test]
    fn builtin_providers_derived() {
        assert!(Derived::compute(js(), stat()).unwrap().providers.is_empty());
        let mut s = stat();
        s.providers = json!({
            "alpha@1.0.0": { "ext-alpha": {
                "name": "Alpha",
                "key": { "origins": ["https://api.alpha.example"], "header": "x-api-key", "prefix": "" },
                "origins": [{ "origin": "https://api.alpha.example" }]
            } }
        });
        let d = Derived::compute(js(), s).unwrap();
        assert_eq!(d.providers.keys().collect::<Vec<_>>(), ["alpha"]);
        let p = &d.providers["alpha"];
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].id, "ext-alpha");
        assert_eq!(p[0].routes()[0].origin, "https://api.alpha.example");
    }

    #[test]
    fn builtin_provider_error_names_builtin() {
        let mut s = stat();
        s.providers = json!({
            "alpha@1.0.0": { "tinfoil": { "name": "Alpha", "origins": [{ "origin": "https://a.example" }] } }
        });
        let e = Derived::compute(js(), s).unwrap_err().to_string();
        assert!(
            e.contains("built-in alpha@1.0.0") && e.contains("pidroid.providers.tinfoil"),
            "{e}"
        );
    }

    #[test]
    fn builtins_must_be_the_directories() {
        let mut j = js();
        j.builtins.remove("beta");
        let e = Derived::compute(j, stat()).unwrap_err().to_string();
        assert!(
            e.contains("the directory beta (under src/builtins or src/core) is not listed"),
            "{e}"
        );
        let mut j = js();
        j.builtins.insert("gamma".into(), vec![]);
        let e = Derived::compute(j, stat()).unwrap_err().to_string();
        assert!(e.contains("lists the built-in gamma"), "{e}");
        // A directory that is also an `otherExtensions` name.
        let mut s = stat();
        s.other_extensions.insert("alpha".into(), vec![]);
        let e = Derived::compute(js(), s).unwrap_err().to_string();
        assert!(e.contains("alpha"), "{e}");
    }

    #[test]
    fn skills_are_checked() {
        for (name, path, why) in [
            ("Bad", "SKILL.md", "valid skill name"),
            ("demo", "../x.md", "relative file path"),
            ("demo", "a//b.md", "relative file path"),
            ("demo", "/abs.md", "relative file path"),
        ] {
            let mut j = js();
            j.skills[0].name = name.into();
            j.skills[0].files.insert(path.into(), "x".into());
            let e = Derived::compute(j, stat()).unwrap_err().to_string();
            assert!(e.contains(why), "{name} {path}: {e}");
        }
        let mut j = js();
        j.skills[0].files.clear();
        assert!(Derived::compute(j, stat())
            .unwrap_err()
            .to_string()
            .contains("no SKILL.md"));
        let mut j = js();
        j.skills.push(j.skills[0].clone());
        assert!(Derived::compute(j, stat())
            .unwrap_err()
            .to_string()
            .contains("two built-in skills"));
    }

    #[test]
    fn catalog_change_is_refused() {
        for which in 0..2 {
            let mut j = js();
            if which == 0 {
                j.catalogs.basic = "0".repeat(64);
            } else {
                j.catalogs.charts = "0".repeat(64);
            }
            assert_eq!(check_catalogs(&j).unwrap_err(), CATALOG_REFUSAL);
            assert_eq!(
                Derived::compute(j, stat()).unwrap_err(),
                DerivedError::Catalog(CATALOG_REFUSAL.into())
            );
        }
        assert_eq!(
            CATALOG_REFUSAL,
            "This edit changes the A2UI component catalog, which needs a new version of PiDroid (the app draws those components)."
        );
    }

    #[test]
    fn catalog_unchanged_passes() {
        check_catalogs(&js()).unwrap();
        let c = embedded_catalogs();
        assert_eq!(c.basic.len(), 64);
        assert_ne!(c.basic, c.charts);
    }

    #[test]
    fn canonical_json_matches_javascript() {
        let v: Value = serde_json::from_str(
            r#"{"b":[1,1.0,2.5,-0.0,1e2,{"d":true,"c":"é\n"}],"a":null,"é":1e-7}"#,
        )
        .unwrap();
        assert_eq!(
            canonical_json(&v),
            r#"{"a":null,"b":[1,1,2.5,0,100,{"c":"é\n","d":true}],"é":1e-7}"#
        );
    }

    #[test]
    fn derived_round_trips_as_json() {
        let d = Derived::compute(js(), stat()).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Derived>(&text).unwrap(), d);
    }
}
