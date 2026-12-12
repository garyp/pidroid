//! The builds: [`build_agent`], [`build_node_module`] and [`derive_static`] over a [`Tree`].

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use rolldown::{BundleFactory, BundleFactoryOptions, BundlerOptions, CodeSplittingMode};
use rolldown_common::{
    ChunkFilenamesOutputOption, HashCharacters, InjectImport, InputItem, IsExternal, Output,
    OutputChunk, OutputFormat, Platform, TsConfig,
};
use rolldown_plugin::__inner::SharedPluginable;
use rolldown_plugin::Plugin;
use rolldown_resolver::Resolver;

use crate::config::BuildConfig;
use crate::plugins::{
    join_relative, ErrorSink, NodeShims, PidroidModules, PublicImports, UnusedPrelude,
};
use crate::treefs::{rel, show, TreeFs, ROOT};
use crate::{BuildError, BuildOutput, ChunkReport, StaticDerived, Tree};

/// The agent's entry module and the built-ins' directory, in the tree.
const AGENT_ENTRY: &str = "src/entry.ts";
const BUILTINS_ROOT: &str = "src/builtins";

/// A diagnostic, reduced to what the error mapping needs (Rolldown's own type has no public fields).
#[derive(Debug)]
struct Diag {
    kind: String,
    message: String,
    /// The module the diagnostic is about (the importer, for a resolve error).
    id: Option<String>,
    /// The specifier, for a resolve error.
    specifier: Option<String>,
    /// `(file, line, column)`, 1-based, when the diagnostic has a source location.
    location: Option<(String, usize, usize)>,
}

fn diag_of(d: &rolldown_error::BuildDiagnostic) -> Diag {
    // Paths in Rolldown's messages are relative to this directory: the tree's root, so they read as tree paths
    // (the default is the process's working directory).
    let opts = rolldown_error::DiagnosticOptions {
        cwd: PathBuf::from(ROOT),
    };
    let rendered = d.to_diagnostic_with(&opts);
    Diag {
        kind: d.kind().to_string(),
        message: d.to_message_with(&opts),
        id: d.id(),
        specifier: d.exporter(),
        location: rendered
            .get_primary_location()
            .map(|(file, line, col, _)| (file, line, col + 1)),
    }
}

/// The error a diagnostic stands for.
fn error_of(d: &Diag) -> BuildError {
    match d.kind.as_str() {
        "PARSE_ERROR" | "TRANSFORM_ERROR" if d.location.is_some() => {
            let (file, line, col) = d.location.clone().expect("checked");
            let file =
                d.id.as_deref()
                    .map_or_else(|| file, |id| show(id).to_string());
            BuildError::Parse {
                file,
                line,
                col,
                msg: d.message.clone(),
            }
        }
        "UNRESOLVED_IMPORT" | "RESOLVE_ERROR" => match (&d.id, &d.specifier) {
            (Some(importer), Some(spec)) => unresolved(importer, spec),
            _ => BuildError::Resolve(d.message.clone()),
        },
        _ => BuildError::Other(d.message.clone()),
    }
}

/// `importer` imports `spec` and the build could not find it. A file of an npm package (or a package) the
/// tree lacks is [`BuildError::NotInApk`]: on the phone the tree holds only the closure of what the bundle
/// uses, so a package file outside it is not there to import. Anything else is [`BuildError::Missing`].
fn unresolved(importer: &str, spec: &str) -> BuildError {
    let importer_rel = show(importer).to_string();
    if spec.starts_with('.') {
        if let Some(target) = rel(importer).and_then(|i| join_relative(i, spec)) {
            return if target.starts_with("node_modules/") {
                BuildError::NotInApk(target)
            } else {
                BuildError::Missing {
                    path: target,
                    importer: importer_rel,
                }
            };
        }
        return BuildError::Missing {
            path: spec.to_string(),
            importer: importer_rel,
        };
    }
    if spec.starts_with('/') {
        return BuildError::Missing {
            path: show(spec).to_string(),
            importer: importer_rel,
        };
    }
    BuildError::NotInApk(spec.to_string())
}

/// The first error of a failed build, deterministically: the plugins' own, else the diagnostics' by text.
fn first_error(sink: &ErrorSink, diags: &[Diag]) -> BuildError {
    if let Some(e) = sink.lock().expect("error sink").first() {
        return e.clone();
    }
    let mut errors: Vec<BuildError> = diags.iter().map(error_of).collect();
    errors.sort_by_key(|e| e.to_string());
    errors
        .into_iter()
        .next()
        .unwrap_or_else(|| BuildError::Other("the build failed without a diagnostic".into()))
}

struct Generated {
    chunks: Vec<Arc<OutputChunk>>,
    warnings: Vec<Diag>,
}

/// Runs Rolldown over `fs` and collects its chunks. `sink` holds what the plugins refused.
fn run(
    fs: &TreeFs,
    opts: BundlerOptions,
    plugins: Vec<SharedPluginable>,
    sink: &ErrorSink,
) -> Result<Generated, BuildError> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| BuildError::Other(format!("cannot start the build runtime: {e}")))?;
    let result = rt.block_on(async {
        let platform = opts.platform.unwrap_or(Platform::Neutral);
        let raw_resolve = opts.resolve.clone().unwrap_or_default();
        let mut factory = BundleFactory::new(BundleFactoryOptions {
            bundler_options: opts,
            plugins,
            session: None,
            disable_tracing_setup: true,
        })
        .map_err(|e| {
            vec![Diag {
                kind: "INVALID_OPTION".into(),
                message: e.to_string(),
                id: None,
                specifier: None,
                location: None,
            }]
        })?;
        let resolver = Arc::new(Resolver::new(
            fs.clone(),
            PathBuf::from(ROOT),
            platform,
            &TsConfig::default(),
            raw_resolve,
        ));
        let bundle = factory.create_bundle_with_fs(fs.clone(), resolver);
        match bundle.generate().await {
            Ok(out) => Ok((
                out.assets,
                out.warnings.iter().map(diag_of).collect::<Vec<_>>(),
            )),
            Err(batched) => Err(batched.into_vec().iter().map(diag_of).collect::<Vec<_>>()),
        }
    });
    drop(rt);
    match result {
        Err(diags) => Err(first_error(sink, &diags)),
        Ok((assets, warnings)) => {
            let chunks = assets
                .into_iter()
                .filter_map(|o| match o {
                    Output::Chunk(c) => Some(c),
                    Output::Asset(_) => None,
                })
                .collect();
            Ok(Generated { chunks, warnings })
        }
    }
}

/// An import the build could not resolve is a warning to Rolldown (it leaves a bare specifier external);
/// here it is an error: the bundle must hold everything it imports.
fn reject_unresolved(warnings: &[Diag]) -> Result<(), BuildError> {
    let mut errors: Vec<BuildError> = warnings
        .iter()
        .filter(|w| w.kind == "UNRESOLVED_IMPORT")
        .map(error_of)
        .collect();
    errors.sort_by_key(|e| e.to_string());
    errors.into_iter().next().map_or(Ok(()), Err)
}

/// The names `export { a, b as c } from "x"` and `export const|let|var|function|class n` declare: what an
/// inject file provides, like esbuild's `inject`.
fn exported_names(source: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find("export ") {
        let after = rest[at + "export ".len()..].trim_start();
        rest = &rest[at + "export ".len()..];
        if let Some(list) = after.strip_prefix('{') {
            if let Some(end) = list.find('}') {
                for item in list[..end].split(',') {
                    let item = item.trim();
                    if let Some(last) = item.split_whitespace().last().filter(|_| !item.is_empty())
                    {
                        names.push(last.to_string());
                    }
                }
            }
        } else {
            for kw in ["const ", "let ", "var ", "function ", "class "] {
                if let Some(decl) = after.strip_prefix(kw) {
                    let name: String = decl
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                        .collect();
                    if !name.is_empty() {
                        names.push(name);
                    }
                }
            }
        }
    }
    names
}

fn inject_imports(tree: &Tree, config: &BuildConfig) -> Result<Vec<InjectImport>, BuildError> {
    let mut out = Vec::new();
    for file in &config.inject {
        let src = tree.files.get(file).ok_or_else(|| {
            BuildError::Other(format!(
                "build-config.json inject: {file} is not in the tree"
            ))
        })?;
        let names = exported_names(&String::from_utf8_lossy(src));
        if names.is_empty() {
            return Err(BuildError::Other(format!("build-config.json inject: {file} exports no names (write `export {{ Name }} from \"...\"`)")));
        }
        for n in names {
            out.push(InjectImport::named(n, None, format!("{ROOT}/{file}")));
        }
    }
    Ok(out)
}

fn resolve_options(platform_node: bool) -> rolldown::ResolveOptions {
    // The agent bundle is neutral: `module` before `main`, the `import` condition. Node-side builds use
    // Rolldown's Node defaults.
    if platform_node {
        rolldown::ResolveOptions::default()
    } else {
        rolldown::ResolveOptions {
            main_fields: Some(vec!["module".into(), "main".into()]),
            condition_names: Some(vec!["import".into(), "default".into()]),
            ..Default::default()
        }
    }
}

fn require_entry(tree: &Tree, entry: &str) -> Result<(), BuildError> {
    if tree.files.contains_key(entry) {
        Ok(())
    } else {
        Err(BuildError::Missing {
            path: entry.to_string(),
            importer: "(entry point)".into(),
        })
    }
}

/// `checkPublicImports`: bundles `<dir>/index.ts` and fails, naming each import, unless it imports only the
/// import map (`virtualSpecs`, `pidroid:*`) and files under `dir`. Nothing is kept.
fn check_public_imports(
    tree: &Tree,
    config: &Arc<BuildConfig>,
    fs: &TreeFs,
    dir: &str,
) -> Result<(), BuildError> {
    node_bundle(tree, config, fs, &format!("{dir}/index.ts"), Some(dir)).map(|_| ())
}

/// One Node ESM file from `entry`. With `public_dir`, imports are policed as for an installed extension.
fn node_bundle(
    tree: &Tree,
    config: &Arc<BuildConfig>,
    fs: &TreeFs,
    entry: &str,
    public_dir: Option<&str>,
) -> Result<Vec<u8>, BuildError> {
    require_entry(tree, entry)?;
    let sink = ErrorSink::default();
    let bad = Arc::new(Mutex::new(Vec::new()));
    let mut plugins: Vec<SharedPluginable> = Vec::new();
    if let Some(dir) = public_dir {
        let mut allowed: BTreeSet<String> = config.virtual_specs.iter().cloned().collect();
        allowed.extend(
            config
                .pidroid_modules
                .iter()
                .map(|(m, _)| format!("pidroid:{m}")),
        );
        plugins.push(PublicImports::new_shared(PublicImports {
            dir: dir.to_string(),
            allowed,
            bad: bad.clone(),
        }));
    }
    plugins.push(PidroidModules::new_shared(PidroidModules {
        config: config.clone(),
        roots: vec![BUILTINS_ROOT.to_string()],
        errors: sink.clone(),
    }));
    let opts = BundlerOptions {
        input: Some(vec![InputItem {
            name: Some("out".into()),
            import: format!("{ROOT}/{entry}"),
        }]),
        cwd: Some(PathBuf::from(ROOT)),
        platform: Some(Platform::Node),
        format: Some(OutputFormat::Esm),
        dir: Some("/out".into()),
        entry_filenames: Some(ChunkFilenamesOutputOption::String("out.mjs".into())),
        code_splitting: Some(CodeSplittingMode::Bool(false)),
        resolve: Some(resolve_options(true)),
        ..Default::default()
    };
    let generated = run(fs, opts, plugins, &sink)?;
    let bad = bad.lock().expect("bad imports");
    if !bad.is_empty() {
        let mut lines = bad.clone();
        lines.sort();
        lines.dedup();
        return Err(BuildError::Banned(format!(
            "a built-in built as an installed extension imports outside the import map:\n{}",
            lines.join("\n")
        )));
    }
    reject_unresolved(&generated.warnings)?;
    match generated.chunks.as_slice() {
        [one] => Ok(one.code.clone().into_bytes()),
        other => Err(BuildError::Other(format!(
            "expected one output file, got {}",
            other.len()
        ))),
    }
}

/// Bundles the agent: `src/entry.ts` and the lazy chunks Rolldown splits off at each `import()`, with the
/// ported plugins, then the checks. The result's `inputs` are every tree file the build read.
pub fn build_agent(tree: &Tree) -> Result<BuildOutput, BuildError> {
    let config = Arc::new(BuildConfig::from_tree(tree)?);
    require_entry(tree, AGENT_ENTRY)?;
    let fs = TreeFs::new(tree);
    // Built as installed extensions would be, first: its words are the ones to read when it fails.
    for dir in &config.public_builtins {
        check_public_imports(
            tree,
            &config,
            &fs.with_new_record(),
            &format!("{BUILTINS_ROOT}/{dir}"),
        )?;
    }
    let fs = fs.with_new_record();
    let sink = ErrorSink::default();
    let opts = BundlerOptions {
        input: Some(vec![InputItem {
            name: Some("agent".into()),
            import: format!("{ROOT}/{AGENT_ENTRY}"),
        }]),
        cwd: Some(PathBuf::from(ROOT)),
        platform: Some(Platform::Neutral),
        format: Some(OutputFormat::Esm),
        dir: Some("/out".into()),
        entry_filenames: Some(ChunkFilenamesOutputOption::String("agent.mjs".into())),
        chunk_filenames: Some(ChunkFilenamesOutputOption::String(
            "chunks/[name]-[hash].mjs".into(),
        )),
        // Base 36: the chunk names stay `[0-9a-z]{8}` (the base-64 default has `-` and `_`).
        hash_characters: Some(HashCharacters::Base36),
        code_splitting: Some(CodeSplittingMode::Bool(true)),
        // Free `Buffer` references (pi-mcp) resolve to the `buffer` package; no global is defined.
        inject: Some(inject_imports(tree, &config)?),
        resolve: Some(resolve_options(false)),
        ..Default::default()
    };
    let plugins = vec![
        PidroidModules::new_shared(PidroidModules {
            config: config.clone(),
            roots: vec![BUILTINS_ROOT.to_string()],
            errors: sink.clone(),
        }),
        NodeShims::new_shared(NodeShims {
            config: config.clone(),
        }),
        UnusedPrelude::new_shared(UnusedPrelude {
            config: config.clone(),
            fs: fs.clone(),
        }),
    ];
    let generated = run(&fs, opts, plugins, &sink)?;
    reject_unresolved(&generated.warnings)?;
    let chunks: Vec<&OutputChunk> = generated.chunks.iter().map(|c| &**c).collect();
    crate::checks::check_agent(&config, &chunks, true)?;

    let names: BTreeSet<&str> = chunks.iter().map(|c| c.filename.as_str()).collect();
    for c in &chunks {
        for import in c.imports.iter().chain(&c.dynamic_imports) {
            if !names.contains(import.as_str()) {
                return Err(BuildError::Resolve(format!(
                    "{} imports {import}, which is not bundled",
                    c.filename
                )));
            }
        }
    }
    let mut entry_source = None;
    let mut rest = BTreeMap::new();
    for c in &chunks {
        if c.filename.as_str() == "agent.mjs" {
            entry_source = Some(c.code.clone().into_bytes());
        } else if c.filename.starts_with("chunks/") && c.filename.ends_with(".mjs") {
            rest.insert(c.filename.to_string(), c.code.clone().into_bytes());
        } else {
            return Err(BuildError::Other(format!(
                "unexpected agent bundle outputs: {}",
                names.iter().copied().collect::<Vec<_>>().join(", ")
            )));
        }
    }
    let entry_source = entry_source
        .ok_or_else(|| BuildError::Other("the agent bundle has no agent.mjs".into()))?;
    let mut report: Vec<ChunkReport> = chunks
        .iter()
        .map(|c| ChunkReport {
            name: c.filename.to_string(),
            imports: c.imports.iter().map(|i| i.to_string()).collect(),
            dynamic_imports: c.dynamic_imports.iter().map(|i| i.to_string()).collect(),
            entry_point: c
                .facade_module_id
                .as_ref()
                .map(|id| show(id.as_ref()).replace('\\', "/")),
            modules: c
                .modules
                .keys
                .iter()
                .zip(&c.modules.values)
                .filter(|(_, m)| m.rendered_byte_length() > 0)
                .map(|(id, m)| {
                    (
                        show(id.as_ref()).replace('\\', "/"),
                        m.rendered_byte_length() as u64,
                    )
                })
                .collect(),
        })
        .collect();
    // The entry first, then the chunks by name.
    report.sort_by(|a, b| (a.name != "agent.mjs", &a.name).cmp(&(b.name != "agent.mjs", &b.name)));
    Ok(BuildOutput {
        entry: "agent.mjs".into(),
        entry_source,
        report,
        chunks: rest.into_iter().collect(),
        inputs: fs.reads(),
    })
}

/// One ESM file for Node from the tree file `entry`, for the checks that run in Node (they bundle the
/// built-ins and import them). With `public_check`, `entry` is a public built-in's `index.ts` and it may import
/// only the import map and its own directory.
pub fn build_node_module(
    tree: &Tree,
    entry: &str,
    public_check: bool,
) -> Result<Vec<u8>, BuildError> {
    let config = Arc::new(BuildConfig::from_tree(tree)?);
    let public_dir = if public_check {
        Some(entry.rsplit_once('/').map_or("", |(d, _)| d))
    } else {
        None
    };
    node_bundle(tree, &config, &TreeFs::new(tree), entry, public_dir)
}

/// One ESM file for Node-free hosts from the tree file `entry`, built as the agent is (platform neutral, the
/// `pidroid:*` modules, the Node shims, the inject file, the prelude plugin) and checked as it is (banned,
/// prelude), but never split. Used for the conformance bundle and the tests that bundle a piece of
/// the agent the way the device would. With `node_external`, `node:*` imports are left in the output (for tests that
/// import the result in Node: some packages import a built-in the device has no use of). With `checked` false the
/// prelude and banned checks are skipped (a test that bundles the codemode sandbox holds the prelude on purpose). The `required` check (pi-mcp's client is in) is not made: a part of the
/// agent need not hold it.
pub fn build_agent_module(
    tree: &Tree,
    entry: &str,
    node_external: bool,
    checked: bool,
) -> Result<Vec<u8>, BuildError> {
    let config = Arc::new(BuildConfig::from_tree(tree)?);
    require_entry(tree, entry)?;
    let fs = TreeFs::new(tree);
    let sink = ErrorSink::default();
    let opts = BundlerOptions {
        input: Some(vec![InputItem {
            name: Some("out".into()),
            import: format!("{ROOT}/{entry}"),
        }]),
        cwd: Some(PathBuf::from(ROOT)),
        platform: Some(Platform::Neutral),
        format: Some(OutputFormat::Esm),
        dir: Some("/out".into()),
        entry_filenames: Some(ChunkFilenamesOutputOption::String("out.mjs".into())),
        code_splitting: Some(CodeSplittingMode::Bool(false)),
        inject: Some(inject_imports(tree, &config)?),
        resolve: Some(resolve_options(false)),
        external: node_external.then(|| {
            IsExternal::Fn(Some(Arc::new(
                |specifier: &str, _: Option<&str>, _: bool| {
                    let external = specifier.starts_with("node:");
                    Box::pin(async move { Ok(external) })
                        as Pin<Box<dyn Future<Output = anyhow::Result<bool>> + Send>>
                },
            )))
        }),
        ..Default::default()
    };
    let plugins = vec![
        PidroidModules::new_shared(PidroidModules {
            config: config.clone(),
            roots: vec![BUILTINS_ROOT.to_string()],
            errors: sink.clone(),
        }),
        NodeShims::new_shared(NodeShims {
            config: config.clone(),
        }),
        UnusedPrelude::new_shared(UnusedPrelude {
            config: config.clone(),
            fs: fs.clone(),
        }),
    ];
    let generated = run(&fs, opts, plugins, &sink)?;
    reject_unresolved(&generated.warnings)?;
    let chunks: Vec<&OutputChunk> = generated.chunks.iter().map(|c| &**c).collect();
    if checked {
        crate::checks::check_agent(&config, &chunks, false)?;
    }
    match chunks.as_slice() {
        [one] => Ok(one.code.clone().into_bytes()),
        other => Err(BuildError::Other(format!(
            "expected one output file, got {}",
            other.len()
        ))),
    }
}

/// What the Rust side needs from the tree without bundling: each built-in's name, version and tool views,
/// and the stamped packages' versions. Each built-in's directory name equals its `package.json` `name`, and it
/// has a `version`, or this fails naming the directory. (The extension's own name, and the views' components
/// against the catalog, are checked where code runs: Task 8a's smoke step.)
pub fn derive_static(tree: &Tree) -> Result<StaticDerived, BuildError> {
    let config = BuildConfig::from_tree(tree)?;
    let prefix = format!("{BUILTINS_ROOT}/");
    let dirs: BTreeSet<&str> = tree
        .files
        .keys()
        .filter_map(|p| p.strip_prefix(prefix.as_str()))
        .filter_map(|r| r.split_once('/').map(|(dir, _)| dir))
        .collect();
    let mut errors = Vec::new();
    let mut views = serde_json::Map::new();
    for dir in dirs {
        let pkg: Option<serde_json::Value> =
            match tree.files.get(&format!("{prefix}{dir}/package.json")) {
                None => None,
                Some(b) => Some(serde_json::from_slice(b).map_err(|e| {
                    BuildError::Other(format!("{prefix}{dir}/package.json is not valid JSON: {e}"))
                })?),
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
        if let (Some(name), Some(v)) = (
            name,
            pkg.as_ref().and_then(|p| p.pointer("/pidroid/toolViews")),
        ) {
            views.insert(format!("{name}@{version}"), v.clone());
        }
    }
    if !errors.is_empty() {
        return Err(BuildError::Other(format!(
            "built-in names disagree:\n{}",
            errors.join("\n")
        )));
    }
    let mut versions = Vec::new();
    for p in &config.stamped_packages {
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
        tool_views: serde_json::Value::Object(views),
        versions,
    })
}
