//! The module source of installed extensions (plan 2a Task 7): the files of each loaded version,
//! transpiled, and the modules Rust generates for them.
//!
//! Module names:
//!
//! ```text
//! agent                          the bundle (loaded at boot; only generated modules import it)
//! ext:<name>@<version>/<path>    a file of an installed version (transpiled JS)
//! install:<name>@<version>       generated: imports the entries, exports install(caps)
//! pidroid:<m>@<name>             generated: export const { <keys> } = pidroidBind("<m>", "<name>")
//! pidroid:ui@<name>@<version>    the same for `pidroid:ui`, whose instance belongs to one version:
//!                                pidroidBind("ui", "<name>", "<version>")
//! <spec>                         generated per import-map spec: re-exports virtualModules["<spec>"]
//! ```
//!
//! A sandbox test run ([`ExtModules::sandbox`], plan 2b Task 5) has no `install:` module; it adds:
//!
//! ```text
//! check:<name>@<version>         generated: imports the entries and refuses a version written for an
//!                                older PiDroid (checkExtensionStyle)
//! test:<name>@<version>          generated: imports the check and then the test file, exports
//!                                run() = runTests()
//! <test spec>                    generated per import-map `test` spec (vitest, pi-ai's test helpers):
//!                                re-exports testModules["<spec>"]
//! pidroid:<m>@<name>             generated: export const { <keys> } = pidroidMock("<m>", "<name>")
//! ```
//!
//! The agent runtime ([`ExtModules::new`]) refuses the test specs like any unmapped package.
//!
//! Like pi-coding-agent's `VIRTUAL_MODULES` (1.8.0 `dist/core/extensions/virtual-modules.js`),
//! an extension's package imports resolve to the host's bundled module instances, never to
//! copies: its `ToolTask` is the Harness's own. Its `pidroid:*` instances are bound to the name
//! of the verified manifest, which Rust writes into the generated module. Everything else is
//! refused, naming the import: paths out of the version's directory, the bundle, other
//! extensions' instances, Node built-ins, unmapped packages. Code compiled by `eval` or `new
//! Function` (base `<input>`) gets nothing.
//!
//! The files are transpiled ([`TranspileCache`], in the isolated converter) when a version is
//! [`add`](ExtModules::add)ed, before its load starts (P12): [`ModuleSource::load`] only returns
//! JS already in memory, and the loader never reads the disk after the pin check.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, RwLock};

use super::snapshot::snapshot_key;
use super::{Manifest, Snapshot, TranspileCache, TranspileError};
use crate::jsbuild::derived::Derived;
use crate::runtime::{imports_core_module, ModuleCode, ModuleSource};

/// The build's facts ([`crate::jsbuild::derived`]): the package specs the bundle serves installed extensions
/// (`virtualModules`) with their export names, the `pidroid:*` modules' keys, the specs only tests import
/// (`testModules`) and the API stamp. They come from the build of the tree the agent runs, set at every boot.
fn derived() -> Arc<Derived> {
    crate::jsbuild::derived::current()
}

/// The API stamp: the bundled packages' versions and a hash of the import map. An installed version whose tests passed
/// under another stamp is tested again. `""` before the first boot, so every version is stale.
pub fn api_stamp() -> String {
    derived().api_stamp.clone()
}

/// The specs an extension may import (in the sandbox, its tests too), for the refusal text.
fn available(sandbox: bool) -> String {
    let d = derived();
    let m = &d.import_map;
    let tests = m.test.keys().filter(|_| sandbox);
    m.specs
        .keys()
        .chain(tests)
        .cloned()
        .chain(m.pidroid.keys().map(|k| format!("pidroid:{k}")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One loaded version: its modules' JS by snapshot path, and its entries.
struct Version {
    name: String,
    version: String,
    /// The snapshot's [`digest`](Snapshot::digest).
    digest: [u8; 32],
    js: BTreeMap<String, String>,
    entries: Vec<String>,
    /// The extension's own sources by path, where `js` is a build of them and its packages.
    sources: Option<BTreeMap<String, String>>,
    /// The ids of the model providers the manifest declares: the entries must export exactly these.
    providers: Vec<String>,
    /// The manifest's `pidroid.declares`.
    declares: BTreeMap<String, Vec<String>>,
    /// The `pidroid.test` file run by `test:<name>@<version>` ([`ExtModules::add_test`]).
    test: Option<String>,
}

/// An installed version's files as JS, ready for [`ExtModules::add`].
pub struct Prepared(Version);

impl Prepared {
    /// The entries of `renamed` (a built-in tool's former name to its current one) whose former
    /// name the code (its test files apart) spells out: a hook or a wrap looking for it silently
    /// stops matching.
    pub(crate) fn former_tool_names(
        &self,
        renamed: &BTreeMap<String, String>,
    ) -> Vec<(String, String)> {
        let part_of_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let spells = |js: &str, name: &str| {
            js.match_indices(name).any(|(at, _)| {
                !js[..at].ends_with(part_of_name)
                    && !js[at + name.len()..].starts_with(part_of_name)
            })
        };
        renamed
            .iter()
            .filter(|(former, _)| {
                self.0
                    .sources
                    .as_ref()
                    .unwrap_or(&self.0.js)
                    .iter()
                    .any(|(path, js)| !path.contains(".test.") && spells(js, former))
            })
            .map(|(former, current)| (former.clone(), current.clone()))
            .collect()
    }
}

/// Transpiles the code files (`.ts`, `.js`, `.mjs`) of `snap` outside its skill directories,
/// whose manifest is `m`, through
/// `cache`. Blocking: run it on a blocking thread, outside the runtime's CPU slice (P12). The
/// error names the file.
pub fn prepare(
    snap: &Snapshot,
    m: &Manifest,
    cache: &TranspileCache,
) -> Result<Prepared, TranspileError> {
    // Skill files are not extension code (plan 2d Task 7): nothing under a skill directory is
    // transpiled, binary or not, so the loader cannot import one, and an entry or import naming
    // one is refused like any other non-module file.
    let roots: Vec<String> = super::skills::extension_skills(snap, m)
        .map_err(TranspileError::Refused)?
        .roots()
        .into_iter()
        .map(|r| format!("{r}/"))
        .collect();
    let mut js = BTreeMap::new();
    for (path, bytes) in &snap.files {
        if ![".ts", ".js", ".mjs"].iter().any(|e| path.ends_with(e))
            || roots.iter().any(|r| path.starts_with(r.as_str()))
        {
            continue;
        }
        let source = std::str::from_utf8(bytes)
            .map_err(|_| TranspileError::Refused(format!("{path}: not UTF-8")))?;
        js.insert(path.clone(), cache.get(path, source)?);
    }
    let entries = m
        .entries
        .iter()
        .map(|e| snapshot_key(e).to_string())
        .collect::<Vec<_>>();
    if let Some(e) = entries.iter().find(|e| !js.contains_key(*e)) {
        return Err(TranspileError::Refused(format!(
            "entry {e} is not a .ts, .js or .mjs file of the extension"
        )));
    }
    Ok(Prepared(Version {
        name: m.name.clone(),
        version: m.version.clone(),
        digest: snap.digest(),
        js,
        entries,
        sources: None,
        providers: m.providers.iter().map(|p| p.id.clone()).collect(),
        declares: m.declares.clone(),
        test: None,
    }))
}

/// The version of `snap`, whose manifest is `m`, as built: its modules `js` by file name, loaded in place of its files.
/// `test` is the built test module, for [`ExtModules::add_test`].
pub fn prepare_built(
    snap: &Snapshot,
    m: &Manifest,
    js: BTreeMap<String, String>,
    entries: Vec<String>,
    test: Option<String>,
) -> Prepared {
    let sources = snap
        .files
        .iter()
        .filter(|(path, _)| [".ts", ".js", ".mjs"].iter().any(|e| path.ends_with(e)))
        .filter_map(|(path, bytes)| Some((path.clone(), String::from_utf8(bytes.clone()).ok()?)))
        .collect();
    Prepared(Version {
        name: m.name.clone(),
        version: m.version.clone(),
        digest: snap.digest(),
        js,
        entries,
        sources: Some(sources),
        providers: m.providers.iter().map(|p| p.id.clone()).collect(),
        declares: m.declares.clone(),
        test,
    })
}

impl Prepared {
    /// The built test module, if it was built with one.
    pub(crate) fn test_module(&self) -> Option<String> {
        self.0.test.clone()
    }
}

/// The [`ModuleSource`] of one runtime: the versions added to it, the generated modules, and
/// (test hooks only) the core's debug probes ([`imports_core_module`]).
#[derive(Default)]
pub struct ExtModules {
    /// By `<name>@<version>`.
    versions: Mutex<BTreeMap<String, Arc<Version>>>,
    /// A sandbox test run's ([`ExtModules::sandbox`]): test specs, mocks and `test:` modules.
    sandbox: bool,
}

impl ExtModules {
    /// The module source of the agent runtime.
    pub fn new() -> Self {
        Self::default()
    }

    /// The module source of one sandbox test run: like [`new`](Self::new), plus the import map's
    /// `test` specs; `pidroid:<m>@<name>` is
    /// `import { pidroidMock } from "agent"; export const { <keys> } = pidroidMock("<m>", "<name>");`.
    pub fn sandbox() -> Self {
        Self {
            sandbox: true,
            ..Self::default()
        }
    }

    /// Adds `p` (in a [`sandbox`](Self::sandbox) source) and returns `test:<name>@<version>`, a
    /// generated module
    /// `import { runTests } from "agent"; import "check:<key>"; import "ext:<key>/<test>"; export function run() { return runTests(); }`.
    /// Err (naming the file) if `test` is not a .ts, .js or .mjs file of `p`.
    pub fn add_test(&self, mut p: Prepared, test: &str) -> Result<String, String> {
        if !self.sandbox {
            return Err("tests run only in the sandbox".into());
        }
        let test = snapshot_key(test);
        if !p.0.js.contains_key(test) {
            return Err(format!(
                "test {test} is not a .ts, .js or .mjs file of the extension"
            ));
        }
        p.0.test = Some(test.to_string());
        let key = format!("{}@{}", p.0.name, p.0.version);
        self.lock().insert(key.clone(), Arc::new(p.0));
        Ok(format!("test:{key}"))
    }

    /// Adds a prepared version; returns the name of its install module, `install:<name>@<version>`.
    pub fn add(&self, p: Prepared) -> String {
        let key = format!("{}@{}", p.0.name, p.0.version);
        self.lock().insert(key.clone(), Arc::new(p.0));
        format!("install:{key}")
    }

    /// Whether `name` `version` was added from files other than those of `digest` (lowercase
    /// hex): a version deleted and installed again. The engine keeps every module it evaluated,
    /// by name, so only a new runtime runs the new files.
    pub fn holds_other(&self, name: &str, version: &str, digest: &str) -> bool {
        self.version(&format!("{name}@{version}")).is_some_and(|v| {
            v.digest
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
                != digest
        })
    }

    /// Whether no version was added (no installed extension loaded or loading).
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Arc<Version>>> {
        self.versions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn version(&self, key: &str) -> Option<Arc<Version>> {
        self.lock().get(key).cloned()
    }

    /// Whether any added version is named `name`.
    fn has_name(&self, name: &str) -> bool {
        self.lock().values().any(|v| v.name == name)
    }

    /// The imports of `v`'s entries (`e0`, `e1`, …) from a generated module, after importing
    /// `from_agent` from the bundle, and the list of them.
    fn import_entries(key: &str, v: &Version, from_agent: &str) -> (String, String) {
        let mut src = format!("import {{ {from_agent} }} from \"agent\";\n");
        for (i, e) in v.entries.iter().enumerate() {
            let path =
                serde_json::to_string(&format!("ext:{key}/{e}")).expect("a string serializes");
            src += &format!("import * as e{i} from {path};\n");
        }
        let list = (0..v.entries.len())
            .map(|i| format!("e{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        (src, list)
    }

    /// The module `install:<key>` (key `<name>@<version>`).
    fn install_source(&self, key: &str) -> Option<String> {
        let v = self.version(key)?;
        let q = |s: &str| serde_json::to_string(s).expect("a string serializes");
        let (mut src, list) = Self::import_entries(key, &v, "installExtension");
        src += &format!(
            "export function install(capabilities) {{ return installExtension({}, {}, [{list}], capabilities, {}, {}); }}\n",
            q(&v.name),
            q(&v.version),
            serde_json::to_string(&v.providers).expect("strings serialize"),
            serde_json::to_string(&v.declares).expect("strings serialize")
        );
        Some(src)
    }

    /// The module `check:<key>` (key `<name>@<version>`).
    fn check_source(&self, key: &str) -> Option<String> {
        let v = self.version(key)?;
        let q = |s: &str| serde_json::to_string(s).expect("a string serializes");
        let (mut src, list) = Self::import_entries(key, &v, "checkExtensionStyle");
        src += &format!(
            "checkExtensionStyle({}, {}, [{list}]);\n",
            q(&v.name),
            q(&v.version)
        );
        Some(src)
    }

    /// The module `test:<key>` (key `<name>@<version>`).
    fn test_source(&self, key: &str) -> Option<String> {
        let test = self.version(key)?.test.clone()?;
        let q = serde_json::to_string(&format!("ext:{key}/{test}")).expect("a string serializes");
        let check = serde_json::to_string(&format!("check:{key}")).expect("a string serializes");
        Some(format!(
            "import {{ runTests }} from \"agent\";\nimport {check};\nimport {q};\nexport function run() {{ return runTests(); }}\n"
        ))
    }

    /// Whether `spec` is a test spec this source serves (sandbox only).
    fn is_test_spec(&self, spec: &str) -> bool {
        self.sandbox && derived().import_map.test.contains_key(spec)
    }
}

/// `ext:<name>@<version>/<path>` split into `(<name>@<version>, <path>)`.
fn split_ext(module: &str) -> Option<(&str, &str)> {
    let rest = module.strip_prefix("ext:")?;
    let (name, rest) = rest.split_once('@')?;
    let (version, path) = rest.split_once('/')?;
    (super::manifest::is_name(name) && super::manifest::is_version(version))
        .then(|| (&module[4..4 + name.len() + 1 + version.len()], path))
}

/// The `pidroid:*` module whose instances belong to one version of an extension.
const UI: &str = "ui";

/// `pidroid:<m>@<name>` split into `(<m>, <name>, None)`, and `pidroid:ui@<name>@<version>`
/// into `("ui", <name>, Some(<version>))`.
fn split_pidroid(module: &str) -> Option<(&str, &str, Option<&str>)> {
    let (m, rest) = module.strip_prefix("pidroid:")?.split_once('@')?;
    Some(match rest.split_once('@') {
        Some((name, version)) if m == UI => (m, name, Some(version)),
        _ => (m, rest, None),
    })
}

/// The snapshot path `spec` (`./…` or `../…`) names from the file at `from`; `None` if it climbs
/// out of the version's directory.
fn join(from: &str, spec: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for seg in spec.split('/') {
        match seg {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

impl ModuleSource for ExtModules {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        let derived = derived();
        let map = &derived.import_map;
        if let Some((key, path)) = split_ext(base) {
            let v = self.version(key).ok_or("imports are not available")?;
            if name.starts_with("./") || name.starts_with("../") {
                let joined = join(path, name)
                    .ok_or_else(|| format!("import {name} escapes the extension"))?;
                return ["", ".ts", ".js", "/index.ts", "/index.js"]
                    .iter()
                    .map(|ext| format!("{joined}{ext}"))
                    .find(|p| v.js.contains_key(p))
                    .map(|p| format!("ext:{key}/{p}"))
                    .ok_or_else(|| format!("import {name}: no such file in the extension"));
            }
            if map.specs.contains_key(name) || self.is_test_spec(name) {
                return Ok(name.to_string());
            }
            if let Some(m) = name.strip_prefix("pidroid:") {
                if map.pidroid.contains_key(m) {
                    // `ui` tells a version that is still loading from one that runs, so each
                    // version has its own. The sandbox's mocks are by name.
                    return Ok(if m == UI && !self.sandbox {
                        format!("pidroid:{m}@{}@{}", v.name, v.version)
                    } else {
                        format!("pidroid:{m}@{}", v.name)
                    });
                }
            }
            return Err(format!(
                "unknown import {name} (available: {})",
                available(self.sandbox)
            ));
        }
        // The modules that import a version's entries: its install, and the sandbox's check.
        if let Some(key) = base
            .strip_prefix("install:")
            .or_else(|| base.strip_prefix("check:").filter(|_| self.sandbox))
        {
            if let Some(v) = self.version(key) {
                let entry = name
                    .strip_prefix("ext:")
                    .and_then(|n| n.strip_prefix(key))
                    .and_then(|n| n.strip_prefix('/'));
                if name == "agent" || entry.is_some_and(|e| v.entries.iter().any(|x| x == e)) {
                    return Ok(name.to_string());
                }
            }
            return Err("imports are not available".into());
        }
        if let Some(key) = base.strip_prefix("test:").filter(|_| self.sandbox) {
            if let Some(test) = self.version(key).and_then(|v| v.test.clone()) {
                if name == "agent"
                    || name == format!("check:{key}")
                    || name == format!("ext:{key}/{test}")
                {
                    return Ok(name.to_string());
                }
            }
            return Err("imports are not available".into());
        }
        let generated = map.specs.contains_key(base)
            || self.is_test_spec(base)
            || split_pidroid(base)
                .is_some_and(|(m, n, _)| map.pidroid.contains_key(m) && self.has_name(n));
        if generated && name == "agent" {
            return Ok(name.to_string());
        }
        // The core's own test probes (test hooks only; nothing in release builds).
        if !generated && imports_core_module(base, name) {
            return Ok(name.to_string());
        }
        Err("imports are not available".into())
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        self.source(name).map(ModuleCode::Source)
    }
}

impl ExtModules {
    /// The ES module source of resolved module `name` ([`ModuleSource::load`]).
    fn source(&self, name: &str) -> Result<String, String> {
        let derived = derived();
        let map = &derived.import_map;
        if let Some((key, path)) = split_ext(name) {
            if let Some(js) = self.version(key).and_then(|v| v.js.get(path).cloned()) {
                return Ok(js);
            }
        } else if let Some(key) = name.strip_prefix("install:") {
            if let Some(src) = self.install_source(key) {
                return Ok(src);
            }
        } else if let Some(key) = name.strip_prefix("check:").filter(|_| self.sandbox) {
            if let Some(src) = self.check_source(key) {
                return Ok(src);
            }
        } else if let Some(key) = name.strip_prefix("test:").filter(|_| self.sandbox) {
            if let Some(src) = self.test_source(key) {
                return Ok(src);
            }
        } else if let Some((m, ext, version)) = split_pidroid(name) {
            if let Some(keys) = map.pidroid.get(m).filter(|_| self.has_name(ext)) {
                // The sandbox gets the mock, which makes no host call.
                let bind = if self.sandbox {
                    "pidroidMock"
                } else {
                    "pidroidBind"
                };
                let args = [Some(m), Some(ext), version]
                    .into_iter()
                    .flatten()
                    .map(|s| serde_json::to_string(s).expect("a string serializes"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Ok(format!(
                    "import {{ {bind} }} from \"agent\";\nexport const {{ {} }} = {bind}({args});\n",
                    keys.join(", "),
                ));
            }
        } else if let Some(names) = map.specs.get(name) {
            return Ok(reexport("virtualModules", name, names));
        } else if let Some(names) = map.test.get(name).filter(|_| self.sandbox) {
            return Ok(reexport("testModules", name, names));
        }
        Err(format!("no module {name}"))
    }
}

/// The one Node module an extension may import. It has a default export, as in Node; the import map's names never
/// hold `default`.
pub(crate) const NODE_PATH: &str = "node:path";

/// A generated module re-exporting `names` of the bundle's `<table>["<spec>"]`.
fn reexport(table: &str, spec: &str, names: &[String]) -> String {
    let default = if spec == NODE_PATH {
        "export default m.default;\n"
    } else {
        ""
    };
    format!(
        "import {{ {table} }} from \"agent\";\nconst m = {table}[{}];\nexport const {{ {} }} = m;\n{default}",
        serde_json::to_string(spec).expect("a string serializes"),
        names.join(", "),
    )
}

/// The names `pidroid:*` host functions accept as `ext` (plan 2a "Lease and identity binding"):
/// the built-ins and the extensions the current runtime loaded. Shared by every runtime's host
/// functions; each runtime's load replaces the loaded set.
#[derive(Clone, Default)]
pub struct KnownExtensions(Arc<RwLock<BTreeSet<String>>>);

impl KnownExtensions {
    /// Replaces the loaded set with `names`.
    pub fn set(&self, names: BTreeSet<String>) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = names;
    }

    /// The loaded extensions' names (the built-ins are not in it).
    pub fn names(&self) -> BTreeSet<String> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Adds loaded extension `name`.
    pub fn insert(&self, name: &str) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_string());
    }

    /// Whether the current runtime loaded installed extension `name`.
    pub fn contains(&self, name: &str) -> bool {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(name)
    }

    /// Removes extension `name` (turned off by the user).
    pub fn remove(&self, name: &str) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
    }

    /// `ext` if it names a built-in or a loaded extension, else
    /// `BadHandle: unknown extension <ext>`.
    pub fn check<'a>(&self, ext: Option<&'a str>) -> Result<&'a str, String> {
        let known = ext.filter(|e| {
            crate::jsbuild::derived::current().builtins.contains_key(*e)
                || self
                    .0
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(*e)
        });
        known.ok_or_else(|| {
            let shown: String = ext
                .unwrap_or("(none)")
                .chars()
                .take(64)
                .map(|c| {
                    if crate::broker::capability::card_unsafe(c) {
                        '\u{FFFD}'
                    } else {
                        c
                    }
                })
                .collect();
            format!("BadHandle: unknown extension {shown}")
        })
    }
}

/// Which extension owns each tool of the current runtime, and the order the extensions loaded in.
/// JS reports an extension's tool names when it installs it (the install module's result, or
/// `ext_runtime_tools` for an extension the runtime makes itself), and Rust attributes a lease
/// to an extension by the tool the gate recorded for it ([`crate::broker::Broker::lease_ext`]),
/// not by the `ext` a host call claims.
///
/// This is advisory, like [`KnownExtensions`]: the rows are what JS reports, so a compromised
/// runtime can misreport them (spec §3 accepts that for integrity controls; the boundary is
/// the capability checks Rust applies to every request). It still stops an extension that is
/// not compromised from acting as another one by mistake. Built-ins' tools come from the
/// build's derived facts and are never reported.
#[derive(Clone, Default)]
pub struct ExtTools(Arc<RwLock<Vec<ExtRow>>>);

/// One installed or runtime-made extension's reported tools.
struct ExtRow {
    ext: String,
    tools: Vec<String>,
    /// Other extensions' tools its wrappers run code around.
    wraps: Vec<String>,
}

impl ExtTools {
    /// Records that `ext` provides `tools`, replacing its earlier row in place (a reinstall keeps
    /// its place in the load order). `_version` is the reported version, which attribution does
    /// not need. Refused, changing nothing, with `invalid: tool <t> belongs to <other>` when
    /// another loaded extension or a built-in owns one of them.
    pub fn set(&self, ext: &str, _version: &str, tools: Vec<String>) -> Result<(), String> {
        let mut rows = self.0.write().unwrap_or_else(|e| e.into_inner());
        let derived = crate::jsbuild::derived::current();
        let builtins = &derived.builtins;
        // By name: an MCP server's extension may report tens of thousands of tools.
        let mut others = std::collections::HashMap::<&str, &str>::new();
        for r in rows.iter().filter(|r| r.ext != ext) {
            for tool in &r.tools {
                others.entry(tool).or_insert(&r.ext);
            }
        }
        for tool in &tools {
            let other = others.get(tool.as_str()).copied().or_else(|| {
                builtins
                    .iter()
                    .find(|(name, owned)| name.as_str() != ext && owned.contains(tool))
                    .map(|(name, _)| name.as_str())
            });
            if let Some(other) = other {
                return Err(format!("invalid: tool {tool} belongs to {other}"));
            }
        }
        let row = ExtRow {
            ext: ext.to_string(),
            tools,
            wraps: Vec::new(),
        };
        match rows.iter_mut().find(|r| r.ext == ext) {
            Some(existing) => *existing = row,
            None => rows.push(row),
        }
        Ok(())
    }

    /// Records the tools of others that `ext`'s wrappers run around; `ext` has reported its own
    /// tools ([`ExtTools::set`], which starts it with none).
    /// Whether that changes what was recorded.
    pub fn set_wraps(&self, ext: &str, wraps: Vec<String>) -> bool {
        let mut rows = self.0.write().unwrap_or_else(|e| e.into_inner());
        match rows.iter_mut().find(|r| r.ext == ext) {
            Some(row) if row.wraps != wraps => {
                row.wraps = wraps;
                true
            }
            _ => false,
        }
    }

    /// The tools of others that the loaded extension `ext`'s wrappers run around.
    pub fn wraps(&self, ext: &str) -> Vec<String> {
        let rows = self.0.read().unwrap_or_else(|e| e.into_inner());
        rows.iter()
            .find(|r| r.ext == ext)
            .map(|r| r.wraps.clone())
            .unwrap_or_default()
    }

    /// Forgets `ext` (it was uninstalled or turned off).
    pub fn release(&self, ext: &str) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|r| r.ext != ext);
    }

    /// Forgets every extension (a new runtime starts empty).
    pub fn clear(&self) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The extension that provides `tool`: a loaded one's reported tool, else a built-in's.
    pub fn owner(&self, tool: &str) -> Option<String> {
        let reported = self
            .0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|r| r.tools.iter().any(|t| t == tool))
            .map(|r| r.ext.clone());
        reported.or_else(|| {
            crate::jsbuild::derived::current()
                .builtins
                .iter()
                .find(|(_, owned)| owned.iter().any(|t| t == tool))
                .map(|(name, _)| name.clone())
        })
    }

    /// Every extension in load order: the built-ins first (by name; the build lists no order),
    /// then the others in the order they loaded.
    pub fn load_order(&self) -> Vec<String> {
        let mut order: Vec<String> = crate::jsbuild::derived::current()
            .builtins
            .keys()
            .cloned()
            .collect();
        let rows = self.0.read().unwrap_or_else(|e| e.into_inner());
        order.extend(rows.iter().map(|r| r.ext.clone()));
        order
    }
}

/// The extension a host call comes from: the one that owns the tool of its live lease `call`
/// ([`crate::broker::Broker::lease_ext`]), so a claim of another extension is
/// `CapabilityDenied: call belongs to <ext>`. Without a lease (none given, ended, or of a tool
/// no extension is known to own) the `claimed` name stands, if `known` accepts it
/// ([`KnownExtensions::check`]). Advisory, as [`ExtTools`] says.
pub fn attributed_ext(
    broker: &crate::broker::Broker,
    tools: &ExtTools,
    known: &KnownExtensions,
    call: Option<&str>,
    claimed: Option<&str>,
) -> Result<String, String> {
    match call.and_then(|token| broker.lease_ext(token, tools)) {
        Some(leased) => match claimed {
            Some(claim) if claim != leased => {
                Err(format!("CapabilityDenied: call belongs to {leased}"))
            }
            _ => Ok(leased),
        },
        None => known.check(claimed).map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsbuild::derived::{embedded_catalogs, ImportMap, JsDerived};
    use pidroid_bundle::StaticDerived;

    /// Sets the registry to a small build as the agent's boot would (the same one every time, so tests may share a
    /// process): the specs and `pidroid:*` modules these tests import, and a `device` built-in.
    fn known_build() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let js = JsDerived {
            builtins: BTreeMap::from([("device".to_owned(), vec![])]),
            import_map: ImportMap {
                specs: BTreeMap::from([
                    (
                        "@earendil-works/pi-durable".to_owned(),
                        names(&["ToolTask", "defineExtension"]),
                    ),
                    (
                        "@earendil-works/pi-durable/tools".to_owned(),
                        names(&["tool"]),
                    ),
                    ("@earendil-works/pi-schema".to_owned(), names(&["Type"])),
                    (
                        "@earendil-works/chord/context".to_owned(),
                        names(&["context"]),
                    ),
                    ("@a2ui/agent".to_owned(), names(&["SkillGenerator"])),
                ]),
                pidroid: BTreeMap::from([(
                    "device".to_owned(),
                    names(&[
                        "ext",
                        "share",
                        "notify",
                        "NotificationTapped",
                        "open",
                        "calendar",
                    ]),
                )]),
                test: BTreeMap::from([
                    (
                        "vitest".to_owned(),
                        names(&[
                            "afterEach",
                            "beforeEach",
                            "describe",
                            "expect",
                            "it",
                            "test",
                            "vi",
                        ]),
                    ),
                    (
                        "@earendil-works/pi-ai/providers/faux".to_owned(),
                        names(&["fauxProvider"]),
                    ),
                ]),
            },
            skills: vec![],
            catalogs: embedded_catalogs(),
        };
        let stat = StaticDerived {
            renamed_tools: Default::default(),
            builtin_dirs: names(&["device"]),
            other_extensions: BTreeMap::new(),
            tool_views: serde_json::json!({}),
            providers: serde_json::json!({}),
            secrets: serde_json::json!({}),
            versions: names(&["@earendil-works/pi-durable@1.2.3"]),
        };
        crate::jsbuild::DerivedRegistry::global()
            .set(Arc::new(Derived::compute(js, stat).unwrap()));
    }

    fn modules() -> ExtModules {
        let m = ExtModules::new();
        let js = |p: &str| (p.to_string(), String::new());
        m.add(Prepared(Version {
            digest: [0; 32],
            name: "greeter".into(),
            version: "1.0.0".into(),
            js: [
                js("index.ts"),
                js("lib/a.ts"),
                js("lib/b/index.js"),
                js("c.js"),
            ]
            .into_iter()
            .collect(),
            entries: vec!["index.ts".into()],
            sources: None,
            providers: vec!["ext-greet".into()],
            declares: BTreeMap::from([("greet".into(), vec!["net".into()])]),
            test: None,
        }));
        m
    }

    const BASE: &str = "ext:greeter@1.0.0/index.ts";

    #[test]
    fn relative_imports_stay_inside() {
        let m = modules();
        assert_eq!(
            m.resolve(BASE, "./lib/a.ts").unwrap(),
            "ext:greeter@1.0.0/lib/a.ts"
        );
        assert_eq!(
            m.resolve(BASE, "./lib/a").unwrap(),
            "ext:greeter@1.0.0/lib/a.ts"
        );
        assert_eq!(
            m.resolve(BASE, "./lib/b").unwrap(),
            "ext:greeter@1.0.0/lib/b/index.js"
        );
        assert_eq!(
            m.resolve("ext:greeter@1.0.0/lib/a.ts", "../c").unwrap(),
            "ext:greeter@1.0.0/c.js"
        );
        for escape in [
            "../x.ts",
            "./../../greeter/1.0.0/index.ts",
            "../pidroid-debug-eval-0",
        ] {
            assert_eq!(
                m.resolve(BASE, escape).unwrap_err(),
                format!("import {escape} escapes the extension")
            );
        }
        assert!(m
            .resolve(BASE, "./missing")
            .unwrap_err()
            .contains("no such file"));
    }

    #[test]
    fn only_mapped_names_resolve() {
        known_build();
        let m = modules();
        assert_eq!(
            m.resolve(BASE, "@earendil-works/pi-durable").unwrap(),
            "@earendil-works/pi-durable"
        );
        assert_eq!(
            m.resolve(BASE, "pidroid:device").unwrap(),
            "pidroid:device@greeter"
        );
        for refused in [
            "agent",
            "pidroid:device@other",
            "pidroid:nope",
            "fs",
            "left-pad",
            "pidroid-debug-shown-x",
            "pidroid-host-check",
            "ext:greeter@1.0.0/index.ts",
            "install:greeter@1.0.0",
            "",
        ] {
            let e = m.resolve(BASE, refused).unwrap_err();
            assert!(
                e.starts_with(&format!("unknown import {refused} (available: ")),
                "{e}"
            );
        }
        // Generated modules import the bundle; nothing else does.
        assert_eq!(
            m.resolve("install:greeter@1.0.0", "agent").unwrap(),
            "agent"
        );
        assert_eq!(
            m.resolve("install:greeter@1.0.0", "ext:greeter@1.0.0/index.ts")
                .unwrap(),
            "ext:greeter@1.0.0/index.ts"
        );
        assert!(m
            .resolve("install:greeter@1.0.0", "ext:greeter@1.0.0/c.js")
            .is_err());
        assert_eq!(
            m.resolve("pidroid:device@greeter", "agent").unwrap(),
            "agent"
        );
        assert_eq!(m.resolve("@a2ui/agent", "agent").unwrap(), "agent");
        assert!(m.resolve("pidroid:device@other", "agent").is_err());
        for base in ["<input>", "null", "", "agent", "ext:other@1.0.0/index.ts"] {
            assert!(m.resolve(base, "agent").is_err(), "{base}");
            assert!(m.resolve(base, "./index.ts").is_err(), "{base}");
        }
    }

    #[test]
    fn generated_modules() {
        known_build();
        let m = modules();
        let install = m.source("install:greeter@1.0.0").unwrap();
        assert!(
            install.contains("import * as e0 from \"ext:greeter@1.0.0/index.ts\";"),
            "{install}"
        );
        assert!(install.contains(
            "installExtension(\"greeter\", \"1.0.0\", [e0], capabilities, [\"ext-greet\"], {\"greet\":[\"net\"]})"
        ));
        let device = m.source("pidroid:device@greeter").unwrap();
        assert!(
            device.contains("pidroidBind(\"device\", \"greeter\")"),
            "{device}"
        );
        assert!(
            device.contains(
                "export const { ext, share, notify, NotificationTapped, open, calendar }"
            ),
            "{device}"
        );
        assert!(m.source("pidroid:device@other").is_err());
        let durable = m.source("@earendil-works/pi-durable").unwrap();
        assert!(
            durable.contains("ToolTask") && durable.contains("defineExtension"),
            "{durable}"
        );
        for refused in [
            "agent",
            "pidroid-host-check",
            "ext:greeter@1.0.0/missing.ts",
            "fs",
            "install:x@1",
        ] {
            assert!(m.source(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn sandbox_serves_tests() {
        known_build();
        let version = || {
            let js = |p: &str| (p.to_string(), String::new());
            Prepared(Version {
                digest: [0; 32],
                name: "greeter".into(),
                version: "1.0.0".into(),
                js: [js("index.ts"), js("test.ts")].into_iter().collect(),
                entries: vec!["index.ts".into()],
                sources: None,
                providers: Vec::new(),
                declares: BTreeMap::new(),
                test: None,
            })
        };
        // The agent runtime refuses test specs and test modules.
        let agent = ExtModules::new();
        assert_eq!(
            agent.add_test(version(), "./test.ts").unwrap_err(),
            "tests run only in the sandbox"
        );
        agent.add(version());
        let e = agent.resolve(BASE, "vitest").unwrap_err();
        assert!(e.starts_with("unknown import vitest (available: "), "{e}");
        assert!(!e.contains("vitest,"), "{e}");
        assert!(agent.source("vitest").is_err());
        assert!(agent.source("test:greeter@1.0.0").is_err());

        let m = ExtModules::sandbox();
        assert_eq!(
            m.add_test(version(), "./README.md").unwrap_err(),
            "test README.md is not a .ts, .js or .mjs file of the extension"
        );
        assert_eq!(
            m.add_test(version(), "./test.ts").unwrap(),
            "test:greeter@1.0.0"
        );
        let run = m.source("test:greeter@1.0.0").unwrap();
        assert_eq!(
            run,
            "import { runTests } from \"agent\";\nimport \"check:greeter@1.0.0\";\nimport \"ext:greeter@1.0.0/test.ts\";\nexport function run() { return runTests(); }\n"
        );
        // The check the test imports first, which only the sandbox has.
        assert_eq!(
            m.source("check:greeter@1.0.0").unwrap(),
            "import { checkExtensionStyle } from \"agent\";\nimport * as e0 from \"ext:greeter@1.0.0/index.ts\";\ncheckExtensionStyle(\"greeter\", \"1.0.0\", [e0]);\n"
        );
        assert_eq!(
            m.resolve("check:greeter@1.0.0", "ext:greeter@1.0.0/index.ts")
                .unwrap(),
            "ext:greeter@1.0.0/index.ts"
        );
        assert!(m
            .resolve("check:greeter@1.0.0", "ext:greeter@1.0.0/test.ts")
            .is_err());
        assert!(agent.source("check:greeter@1.0.0").is_err());
        assert_eq!(m.resolve("test:greeter@1.0.0", "agent").unwrap(), "agent");
        assert_eq!(
            m.resolve("test:greeter@1.0.0", "ext:greeter@1.0.0/test.ts")
                .unwrap(),
            "ext:greeter@1.0.0/test.ts"
        );
        assert!(m
            .resolve("test:greeter@1.0.0", "ext:greeter@1.0.0/index.ts")
            .is_err());
        assert!(m.resolve("test:other@1.0.0", "agent").is_err());
        for spec in ["vitest", "@earendil-works/pi-ai/providers/faux"] {
            assert_eq!(m.resolve("ext:greeter@1.0.0/test.ts", spec).unwrap(), spec);
            assert_eq!(m.resolve(spec, "agent").unwrap(), "agent");
            assert!(m.resolve(spec, "./x").is_err());
            assert!(m.resolve(spec, "vitest").is_err());
        }
        let vitest = m.source("vitest").unwrap();
        assert!(vitest.contains("testModules[\"vitest\"]"), "{vitest}");
        assert!(
            vitest
                .contains("export const { afterEach, beforeEach, describe, expect, it, test, vi }"),
            "{vitest}"
        );
        let device = m.source("pidroid:device@greeter").unwrap();
        assert!(
            device.contains("pidroidMock(\"device\", \"greeter\")"),
            "{device}"
        );
        assert!(!device.contains("pidroidBind"), "{device}");
        let e = m
            .resolve("ext:greeter@1.0.0/test.ts", "left-pad")
            .unwrap_err();
        assert!(e.contains("vitest"), "{e}");
    }

    #[test]
    fn api_stamp_is_the_maps() {
        // Before a build is loaded the stamp is empty (nothing can be recorded under it, `ExtensionStore`); the
        // build the agent loads sets it.
        let empty = crate::jsbuild::DerivedRegistry::default();
        assert_eq!(empty.current().api_stamp, "");
        known_build();
        let s = api_stamp();
        assert!(
            s.starts_with("@earendil-works/pi-durable@1.2.3 map:"),
            "{s}"
        );
        assert_eq!(s.len(), "@earendil-works/pi-durable@1.2.3 map:".len() + 12);
    }

    #[test]
    fn known_extensions() {
        known_build();
        let k = KnownExtensions::default();
        assert_eq!(k.check(Some("device")), Ok("device"));
        assert_eq!(
            k.check(Some("ghost")),
            Err("BadHandle: unknown extension ghost".into())
        );
        assert!(k.check(None).is_err());
        k.insert("ghost");
        assert_eq!(k.check(Some("ghost")), Ok("ghost"));
        k.set(BTreeSet::new());
        assert!(k.check(Some("ghost")).is_err());
    }
}
