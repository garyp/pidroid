//! [`build_extension`]: an installed extension bundled with the packages its lock names.
//!
//! The tree holds the extension under [`EXT`] (its own files, and its packages under `ext/node_modules/`), and from
//! the base only what the build may add: `build-config.json`, the Node shims and the packages they import. Every
//! file under `ext/` is untrusted.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arcstr::ArcStr;
use rolldown::{BundlerOptions, CodeSplittingMode};
use rolldown_common::{
    ChunkFilenamesOutputOption, HashCharacters, ImportKind, InputItem, ModuleType, OutputChunk,
    OutputFormat, Platform, ResolvedExternal, TsConfig,
};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};
use rolldown_resolver::Resolver;
use serde_json::Value;

use crate::build::{inject_imports, reject_unresolved, report_of, run};
use crate::config::BuildConfig;
use crate::plugins::{join_relative, refuse, ErrorSink};
use crate::treefs::{rel, show, TreeFs, ROOT};
use crate::{relative_inside, BuildError, BuildOutput, BuildRequest, Tree};

/// Where the extension is in the tree.
const EXT: &str = "ext";
/// Where its packages' files are.
const PACKAGES: &str = "ext/node_modules/";
/// The base's packages are moved here, where only the shims and injected files find them: resolution walks up from
/// the importer, and nothing under `ext/` passes this folder.
const BASE_PACKAGES: &str = "src/node-shims/node_modules/";

const SHARED: &str = "\0shared:";
const MISSING: &str = "\0missing:";

/// Node's own modules, which a package names with or without `node:`.
const NODE_MODULES: [&str; 40] = [
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "worker_threads",
    "zlib",
];

fn is_node_module(spec: &str) -> bool {
    spec.starts_with("node:") || NODE_MODULES.contains(&spec.split('/').next().unwrap_or(spec))
}

/// The package a bare spec belongs to: `@s/n/sub` -> `@s/n`.
fn package_of(spec: &str) -> &str {
    let slashes = if spec.starts_with('@') { 2 } else { 1 };
    match spec.match_indices('/').nth(slashes - 1) {
        Some((end, _)) => &spec[..end],
        None => spec,
    }
}

/// The name of the package the module at `path` (under [`PACKAGES`]) is in.
fn package_at(path: &str) -> &str {
    let under = path.rsplit("node_modules/").next().unwrap_or(path);
    package_of(under)
}

/// What a message calls the module at the tree path `importer`, under `ext/`.
fn who(importer: &str) -> String {
    if importer.starts_with(PACKAGES) {
        format!("the package {}", package_at(importer))
    } else {
        show(importer).trim_start_matches("ext/").to_string()
    }
}

/// The folder of `path`; `""` at the root.
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The import policy of an extension's build.
#[derive(Debug)]
struct ExtensionImports {
    shims: BTreeMap<String, String>,
    /// The build's injected files, as the build imports them into a module that uses what they export.
    injected: BTreeSet<String>,
    shared: BTreeMap<String, Vec<String>>,
    tree: Arc<Tree>,
    errors: ErrorSink,
    /// Resolves as the build does, to see where an import ends ([`ExtensionImports::stays_inside`]).
    resolver: Resolver<TreeFs>,
}

impl ExtensionImports {
    /// Whether the tree holds the package `name` where `importer` would find it.
    fn holds(&self, importer: &str, name: &str) -> bool {
        let mut dir = parent(importer);
        loop {
            if !dir.ends_with("node_modules") {
                let prefix = format!("{dir}/node_modules/{name}/");
                if self
                    .tree
                    .files
                    .range(prefix.clone()..)
                    .next()
                    .is_some_and(|(p, _)| p.starts_with(&prefix))
                {
                    return true;
                }
            }
            if dir == EXT || dir.is_empty() {
                return false;
            }
            dir = parent(dir);
        }
    }

    /// Whether the `browser` map of the package `importer` is in says what `spec` is there.
    fn browser_maps(&self, importer: &str, spec: &str) -> bool {
        let mut dir = parent(importer);
        while !dir.is_empty() {
            if let Some(bytes) = self.tree.files.get(&format!("{dir}/package.json")) {
                return serde_json::from_slice::<Value>(bytes)
                    .ok()
                    .and_then(|p| p.get("browser")?.as_object().map(|b| b.contains_key(spec)))
                    .unwrap_or(false);
            }
            dir = parent(dir);
        }
        false
    }

    /// Refuses an import from under `ext/` that the resolver would end outside it. The specifier alone does not show
    /// that: a path inside a package's name, its `main` or its `browser` map can each climb out.
    fn stays_inside(&self, args: &HookResolveIdArgs<'_>) -> anyhow::Result<()> {
        let spec = args.specifier;
        let Some(importer) = args.importer.filter(|i| {
            rel(i).is_some_and(|path| path.starts_with("ext/")) && !self.injected.contains(spec)
        }) else {
            return Ok(());
        };
        // What does not resolve is reported by the build itself.
        let Ok(to) = self
            .resolver
            .resolve(Some(Path::new(importer)), spec, args.kind, false)
        else {
            return Ok(());
        };
        let outside = rel(&to.path)
            .is_some_and(|path| !path.starts_with("ext/") || path.split('/').any(|s| s == ".."));
        if outside {
            return Err(self.refused(format!(
                "{} imports {spec}, which is outside the extension",
                who(rel(importer).unwrap_or(importer))
            )));
        }
        Ok(())
    }

    fn refused(&self, text: String) -> anyhow::Error {
        refuse(&self.errors, BuildError::Resolve(text))
    }

    fn resolve(&self, args: &HookResolveIdArgs<'_>) -> HookResolveIdReturn {
        let external = |id: &str| {
            let mut out = HookResolveIdOutput::from_id(id.to_string());
            out.external = Some(ResolvedExternal::Bool(true));
            Ok(Some(out))
        };
        let spec = args.specifier;
        if args.importer.is_some_and(|i| i.starts_with(SHARED)) {
            return external(spec);
        }
        // Entries, and what the shims and the base's packages import.
        let Some(importer) = args.importer.and_then(rel) else {
            return Ok(None);
        };
        if !importer.starts_with("ext/") {
            return Ok(None);
        }
        let from_package = importer.starts_with(PACKAGES);
        let who = who(importer);
        if spec.starts_with("pidroid:") {
            return match from_package {
                false => external(spec),
                true => Err(self.refused(format!(
                    "{who} imports {spec}: only the extension's own code may import pidroid:* modules"
                ))),
            };
        }
        let relative =
            spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../");
        if relative {
            return match join_relative(importer, spec) {
                Some(target) if target == EXT || target.starts_with("ext/") => Ok(None),
                _ => Err(self.refused(format!(
                    "{who} imports {spec}, which is outside the extension"
                ))),
            };
        }
        if self.injected.contains(spec) {
            return Ok(None);
        }
        if spec.starts_with('/') {
            return Err(self.refused(format!(
                "{who} imports {spec}, which is outside the extension"
            )));
        }
        // A package's own `imports` map.
        if spec.starts_with('#') {
            return Ok(None);
        }
        let shared = if spec == "path" { "node:path" } else { spec };
        if self.shared.contains_key(shared) {
            return Ok(Some(HookResolveIdOutput::from_id(format!(
                "{SHARED}{shared}"
            ))));
        }
        let package = package_of(spec);
        let others: Vec<&str> = self
            .shared
            .keys()
            .filter(|s| package_of(s) == package)
            .map(String::as_str)
            .collect();
        if !others.is_empty() {
            return Err(self.refused(format!(
                "{who} imports {spec}: {package} is shared with PiDroid, and only these of its modules can be imported: {}",
                others.join(", ")
            )));
        }
        let node = is_node_module(spec);
        if from_package {
            if node && self.browser_maps(importer, spec) {
                return Ok(None);
            }
            // `pako` here is a package like any other: PiDroid's shim for it is its own size cap.
            if let Some(shim) = self.shims.get(spec).filter(|_| spec != "pako") {
                return Ok(Some(HookResolveIdOutput::from_id(format!("{ROOT}/{shim}"))));
            }
        }
        // `buffer` and the like name both a Node module and a package of the same job.
        if !spec.starts_with("node:") && self.holds(importer, package) {
            return Ok(None);
        }
        if node {
            return Err(self.refused(match from_package {
                true => format!("{who} needs Node's {spec}, which PiDroid does not have"),
                false => format!(
                    "{who} imports {spec}: an extension's own code may import only node:path of Node's modules"
                ),
            }));
        }
        if from_package && args.kind == ImportKind::Require {
            return Ok(Some(HookResolveIdOutput::from_id(format!(
                "{MISSING}{spec}"
            ))));
        }
        Err(self.refused(format!(
            "{who} imports {spec}, which the extension's lock does not bring"
        )))
    }
}

impl Plugin for ExtensionImports {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("extension-imports")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let resolved = self.resolve(args)?;
        if resolved.is_none() {
            self.stays_inside(args)?;
        }
        Ok(resolved)
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let code = if let Some(spec) = args.id.strip_prefix(SHARED) {
            let mut code = format!("export * from {spec:?};\n");
            if self
                .shared
                .get(spec)
                .is_some_and(|names| names.iter().any(|n| n == "default"))
            {
                code.push_str(&format!("export {{ default }} from {spec:?};\n"));
            }
            code
        } else if let Some(spec) = args.id.strip_prefix(MISSING) {
            // CommonJS, so that it runs when it is required and not before: a `try` around the require catches it.
            let message = format!("Cannot find package {spec:?}");
            format!("module.exports = (() => {{ throw new Error({message:?}); }})();\n")
        } else {
            return Ok(None);
        };
        Ok(Some(HookLoadOutput {
            code: ArcStr::from(code),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }
}

/// The tree path of `path` under `ext/`.
fn entry_path(tree: &Tree, path: &str) -> Result<String, BuildError> {
    let path = path.strip_prefix("./").unwrap_or(path);
    let full = format!("{EXT}/{path}");
    if !relative_inside(path) || full.starts_with(PACKAGES) || !tree.files.contains_key(&full) {
        return Err(BuildError::Missing {
            path: path.to_string(),
            importer: "(entry point)".into(),
        });
    }
    Ok(full)
}

/// Bundles the extension in `tree` with its packages: the entries as `e0.mjs`, `e1.mjs`, …, the test as `test.mjs`
/// and what they share as `chunk-<hash>.mjs`, all in one folder. The output imports nothing but `pidroid:*`, the
/// shared specs and its own files.
pub fn build_extension(tree: &Tree, request: &BuildRequest) -> Result<BuildOutput, BuildError> {
    let tree = Arc::new(Tree {
        files: tree
            .files
            .iter()
            .map(|(path, data)| match path.strip_prefix("node_modules/") {
                Some(rest) => (format!("{BASE_PACKAGES}{rest}"), data.clone()),
                None => (path.clone(), data.clone()),
            })
            .collect(),
    });
    let config = BuildConfig::from_tree(&tree)?;
    if request.entries.is_empty() {
        return Err(BuildError::Other(
            "there is nothing to build: no entry".into(),
        ));
    }
    let mut input = Vec::new();
    let named = request
        .entries
        .iter()
        .enumerate()
        .map(|(i, path)| (format!("e{i}"), path))
        .chain(request.test.iter().map(|path| ("test".to_string(), path)));
    for (name, path) in named {
        input.push(InputItem {
            name: Some(name),
            import: format!("{ROOT}/{}", entry_path(&tree, path)?),
        });
    }
    let fs = TreeFs::new(&tree);
    let sink = ErrorSink::default();
    let resolve = rolldown::ResolveOptions {
        main_fields: Some(vec!["module".into(), "main".into()]),
        condition_names: Some(vec!["browser".into(), "import".into(), "default".into()]),
        alias_fields: Some(vec![vec!["browser".into()]]),
        ..Default::default()
    };
    let opts = BundlerOptions {
        input: Some(input),
        cwd: Some(PathBuf::from(ROOT)),
        platform: Some(Platform::Neutral),
        format: Some(OutputFormat::Esm),
        dir: Some("/out".into()),
        entry_filenames: Some(ChunkFilenamesOutputOption::String("[name].mjs".into())),
        chunk_filenames: Some(ChunkFilenamesOutputOption::String(
            "chunk-[hash].mjs".into(),
        )),
        hash_characters: Some(HashCharacters::Base36),
        code_splitting: Some(CodeSplittingMode::Bool(true)),
        inject: Some(inject_imports(&tree, &config)?),
        resolve: Some(resolve.clone()),
        ..Default::default()
    };
    let plugin = ExtensionImports {
        shims: config.shims.clone(),
        injected: config
            .inject
            .iter()
            .map(|f| format!("{ROOT}/{f}"))
            .collect(),
        shared: request.shared.clone(),
        tree: tree.clone(),
        errors: sink.clone(),
        resolver: Resolver::new(
            fs.with_new_record(),
            PathBuf::from(ROOT),
            Platform::Neutral,
            &TsConfig::default(),
            resolve,
        ),
    };
    let generated = run(&fs, opts, vec![ExtensionImports::new_shared(plugin)], &sink)?;
    reject_unresolved(&generated.warnings)?;
    let chunks: Vec<&OutputChunk> = generated.chunks.iter().map(|c| &**c).collect();

    let names: BTreeSet<&str> = chunks.iter().map(|c| c.filename.as_str()).collect();
    for chunk in &chunks {
        for import in chunk.imports.iter().chain(&chunk.dynamic_imports) {
            let import = import.as_str();
            if !names.contains(import)
                && !import.starts_with("pidroid:")
                && !request.shared.contains_key(import)
            {
                return Err(BuildError::Resolve(format!(
                    "the bundle still imports {import}"
                )));
            }
        }
    }
    let mut entry_source = None;
    let mut rest = BTreeMap::new();
    for chunk in &chunks {
        let code = chunk.code.clone().into_bytes();
        match chunk.filename.as_str() {
            "e0.mjs" => entry_source = Some(code),
            name if !name.contains('/') && name.ends_with(".mjs") => {
                rest.insert(name.to_string(), code);
            }
            name => {
                return Err(BuildError::Other(format!("unexpected build output {name}")));
            }
        }
    }
    Ok(BuildOutput {
        entry: "e0.mjs".into(),
        entry_source: entry_source
            .ok_or_else(|| BuildError::Other("the build has no e0.mjs".into()))?,
        report: report_of(&chunks, "e0.mjs"),
        chunks: rest.into_iter().collect(),
        inputs: fs.reads(),
    })
}
