//! The Rolldown plugins: ports of `build-plugin.mjs`'s `pidroidModules`, of `build.mjs`'s `alias` (the Node
//! shims) and `unusedPrelude`, and the import policy of `checkPublicImports`.
//!
//! A plugin that refuses an import records a typed [`BuildError`] in the build's shared sink before it returns
//! its `anyhow` error: Rolldown wraps a plugin's error into a diagnostic whose text only its renderer sees, so
//! the sink is how the build reports the plugin's own words.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use arcstr::ArcStr;
use rolldown_common::side_effects::HookSideEffects;
use rolldown_common::{ModuleType, ResolvedExternal};
use rolldown_fs::FileSystem;
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage,
    Plugin, PluginContext, SharedLoadPluginContext, SharedTransformPluginContext,
};

use crate::config::{BuildConfig, Format};
use crate::treefs::{rel, show, TreeFs, ROOT};
use crate::BuildError;

/// Errors the plugins raised, in the order raised.
pub type ErrorSink = Arc<Mutex<Vec<BuildError>>>;

/// The virtual module's id prefix; `\0` marks it as not a file.
const VIRTUAL: &str = "\0pidroid:";

/// `a/b/c.ts` and `../x.js` to `a/b/../x.js` resolved: the tree path of a relative specifier, or `None` when
/// it climbs out of the tree.
pub fn join_relative(importer_rel: &str, specifier: &str) -> Option<String> {
    let mut parts: Vec<&str> = importer_rel.split('/').collect();
    parts.pop();
    for seg in specifier.split('/') {
        match seg {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// `^[a-z0-9-]{1,64}$`: the extension names (directory names under a root).
fn is_ext_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The extension `importer` belongs to: the first directory under one of `roots`, or `None`.
fn extension_of(importer_rel: &str, roots: &[String]) -> Option<String> {
    for root in roots {
        let Some(under) = importer_rel
            .strip_prefix(root.as_str())
            .and_then(|r| r.strip_prefix('/'))
        else {
            continue;
        };
        let parts: Vec<&str> = under.split('/').collect();
        // A file directly in the root belongs to no extension.
        if parts.len() < 2 {
            continue;
        }
        return is_ext_name(parts[0]).then(|| parts[0].to_string());
    }
    None
}

fn refuse(sink: &ErrorSink, err: BuildError) -> anyhow::Error {
    let text = err.to_string();
    sink.lock().expect("error sink").push(err);
    anyhow::anyhow!(text)
}

/// The `pidroid:*` modules (spec 7.2, 7.7): each built-in extension gets its own instance. `pidroid:<m>`
/// imported from `<root>/<ext>/**` resolves to a virtual module, one per (module, extension), whose exports are
/// `bind("<ext>")` of `src/pidroid/<m>.ts`. Importing one from anywhere else fails the build, naming the file.
#[derive(Debug)]
pub struct PidroidModules {
    pub config: Arc<BuildConfig>,
    /// Directories (tree paths) whose subdirectories are built-in extensions.
    pub roots: Vec<String>,
    pub errors: ErrorSink,
}

impl Plugin for PidroidModules {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("pidroid-modules")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let Some(module) = args.specifier.strip_prefix("pidroid:") else {
            return Ok(None);
        };
        let where_ = args.importer.map_or("(entry point)", show);
        if self.config.module_keys(module).is_none() {
            return Err(refuse(
                &self.errors,
                BuildError::Resolve(format!(
                    "unknown module {}, imported from {where_}",
                    args.specifier
                )),
            ));
        }
        let Some(ext) = args
            .importer
            .and_then(rel)
            .and_then(|i| extension_of(i, &self.roots))
        else {
            let under = self
                .roots
                .iter()
                .map(|r| format!("{r}/<ext>/"))
                .collect::<Vec<_>>()
                .join(" or ");
            return Err(refuse(
                &self.errors,
                BuildError::Resolve(format!(
                    "{} imported from {where_}: only a built-in extension (a file under {under}) may import pidroid:* modules",
                    args.specifier
                )),
            ));
        };
        Ok(Some(HookResolveIdOutput::from_id(format!(
            "{VIRTUAL}{module}@{ext}"
        ))))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let Some(rest) = args.id.strip_prefix(VIRTUAL) else {
            return Ok(None);
        };
        let Some((module, ext)) = rest.split_once('@') else {
            return Ok(None);
        };
        let Some(keys) = self.config.module_keys(module) else {
            return Ok(None);
        };
        let source = format!("{ROOT}/src/pidroid/{module}.ts");
        let code = format!(
            "import {{ bind }} from {source:?};\nexport const {{ {} }} = bind({ext:?});\n",
            keys.join(", ")
        );
        Ok(Some(HookLoadOutput {
            code: ArcStr::from(code),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }))
    }
}

/// `build.mjs`'s `alias`: the Node built-ins (`fs`, `node:fs`, ...) and `cross-spawn` resolve to their shims.
/// Exact specifiers only.
#[derive(Debug)]
pub struct NodeShims {
    pub config: Arc<BuildConfig>,
}

impl Plugin for NodeShims {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("node-shims")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok(self
            .config
            .shims
            .get(args.specifier)
            .map(|p| HookResolveIdOutput::from_id(format!("{ROOT}/{p}"))))
    }
}

/// `build-config.json`'s `aliases`: an import a package makes resolves to a file of the tree instead, so a
/// dependency's heavy or Node-only imports can be left out (or served by a smaller stand-in) for one package only.
/// The importer's tree path must start with the alias's `importer`, and the specifier must be the one written in the
/// source.
#[derive(Debug)]
pub struct Aliases {
    pub config: Arc<BuildConfig>,
    /// Indexes into `config.aliases` of the entries that redirected an import.
    pub used: UsedSet,
}

/// Indexes of the config entries a build used.
pub type UsedSet = Arc<Mutex<BTreeSet<usize>>>;

/// Whether a module at tree path `path` is one an alias's `importer` names: a directory (ending in `/`) holds it, or
/// the importer is the module's own path. `pkg` therefore never matches `pkg-evil/x.js`.
pub fn importer_matches(importer: &str, path: &str) -> bool {
    if importer.ends_with('/') {
        path.starts_with(importer)
    } else {
        path == importer
    }
}

impl Plugin for Aliases {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("aliases")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let Some(importer) = args.importer.and_then(rel) else {
            return Ok(None);
        };
        let found = self.config.aliases.iter().enumerate().find(|(_, a)| {
            a.specifier == args.specifier && importer_matches(&a.importer, importer)
        });
        Ok(found.map(|(i, a)| {
            self.used.lock().unwrap().insert(i);
            HookResolveIdOutput::from_id(format!("{ROOT}/{}", a.to))
        }))
    }
}

/// `build-config.json`'s `patches`: a module's free references to a global (`fetch`) are another module's export, so a
/// dependency that calls the global directly can be given a particular implementation without touching the global
/// itself. The module gets an import (or, for CommonJS, a `require`) of that name ahead of its own code.
#[derive(Debug)]
pub struct Patches {
    pub config: Arc<BuildConfig>,
    /// Indexes into `config.patches` of the entries applied to a module.
    pub used: UsedSet,
}

impl Plugin for Patches {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("patches")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Transform
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let Some(file) = rel(args.id) else {
            return Ok(None);
        };
        let mut head = String::new();
        for (i, patch) in self
            .config
            .patches
            .iter()
            .enumerate()
            .filter(|(_, p)| p.file == file)
        {
            self.used.lock().unwrap().insert(i);
            let from = format!("{ROOT}/{}", patch.from);
            match patch.format {
                Format::Esm => {
                    head.push_str(&format!("import {{ {} }} from {from:?};\n", patch.name))
                }
                Format::Cjs => head.push_str(&format!(
                    "const {{ {} }} = require({from:?});\n",
                    patch.name
                )),
            }
        }
        if head.is_empty() {
            return Ok(None);
        }
        Ok(Some(HookTransformOutput {
            code: Some(format!("{head}{}", args.code)),
            ..Default::default()
        }))
    }
}

/// `build.mjs`'s `unusedPrelude`: pi-codemode's `vm.js` and `prelude-source.js` hold the codemode prelude, which
/// only the codemode child may hold, and `vm.js` hashes it at module load, which would keep it. The package sets
/// no `sideEffects`; this says, for the files `noSideEffects` names only, what that field would, so they are
/// dropped when none of their exports is used. Upstream text is not touched. If upstream ever makes one of
/// their exports live, the prelude check after the build fails.
///
/// Only relative specifiers are handled, resolved here against the importer: a plugin's `ctx.resolve` returns
/// NotFound for them. pi-codemode imports both files that way.
#[derive(Debug)]
pub struct UnusedPrelude {
    pub config: Arc<BuildConfig>,
    pub fs: TreeFs,
}

impl Plugin for UnusedPrelude {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("unused-codemode-prelude")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        if !args.specifier.starts_with('.') {
            return Ok(None);
        }
        let Some(importer) = args.importer.and_then(rel) else {
            return Ok(None);
        };
        let Some(target) = join_relative(importer, args.specifier) else {
            return Ok(None);
        };
        if !self
            .config
            .no_side_effects
            .iter()
            .any(|re| re.is_match(&target))
        {
            return Ok(None);
        }
        let id = format!("{ROOT}/{target}");
        if !self.fs.exists(Path::new(&id)) {
            return Ok(None);
        }
        let mut out = HookResolveIdOutput::from_id(id);
        out.side_effects = Some(HookSideEffects::False);
        Ok(Some(out))
    }
}

/// `browserBuilds`: an import of a listed package, or a relative import of one of its files, resolves to the file
/// the package's browser build uses in its place ([`BuildConfig::browser_builds`]). It is for packages whose Node
/// build imports Node-only modules the runtime does not have.
#[derive(Debug)]
pub struct BrowserBuilds {
    pub config: Arc<BuildConfig>,
}

impl Plugin for BrowserBuilds {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("browser-builds")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let map = &self.config.browser_builds;
        if map.is_empty() {
            return Ok(None);
        }
        let to = if args.specifier.starts_with('.') {
            let Some(importer) = args.importer.and_then(rel) else {
                return Ok(None);
            };
            join_relative(importer, args.specifier).and_then(|t| map.get(&t))
        } else {
            map.get(args.specifier)
        };
        Ok(to.map(|to| HookResolveIdOutput::from_id(format!("{ROOT}/{to}"))))
    }
}

/// `checkPublicImports`: the module graph of a public built-in may import only the import map (`allowed`) and
/// files under its own directory; anything else is recorded in `bad` (and left external so the build goes on to
/// list every one).
#[derive(Debug)]
pub struct PublicImports {
    /// The built-in's directory, a tree path (`src/builtins/web-fetch`).
    pub dir: String,
    pub allowed: BTreeSet<String>,
    pub bad: Arc<Mutex<Vec<String>>>,
}

impl Plugin for PublicImports {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("public-imports")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        // The entry has no importer; Rolldown's own runtime module (`\0rolldown/runtime.js`, which a Node
        // build gives an import of `node:module`) is not in the tree.
        let Some(importer) = args.importer.filter(|i| rel(i).is_some()) else {
            return Ok(None);
        };
        let external = |id: &str| {
            let mut out = HookResolveIdOutput::from_id(id.to_string());
            out.external = Some(ResolvedExternal::Bool(true));
            Ok(Some(out))
        };
        if self.allowed.contains(args.specifier) {
            return external(args.specifier);
        }
        let importer_rel = rel(importer).unwrap_or(importer);
        if args.specifier.starts_with('.') {
            if let Some(target) = join_relative(importer_rel, args.specifier) {
                if target
                    .strip_prefix(self.dir.as_str())
                    .is_some_and(|r| r.starts_with('/'))
                {
                    return Ok(None);
                }
            }
        }
        let name = self.dir.rsplit('/').next().unwrap_or(&self.dir);
        let from = importer_rel
            .strip_prefix(self.dir.as_str())
            .map_or(importer_rel, |r| r.trim_start_matches('/'));
        self.bad
            .lock()
            .expect("bad imports")
            .push(format!("{name}/{from} imports {}", args.specifier));
        external(args.specifier)
    }
}

/// The `aliases` and `patches` entries a full build never used: each names a file or import that no longer exists
/// (a dependency moved), and a redirect that silently stops applying could ship the real, unwanted code.
pub fn unused_redirects(
    config: &BuildConfig,
    aliases: &Mutex<BTreeSet<usize>>,
    patches: &Mutex<BTreeSet<usize>>,
) -> Result<(), BuildError> {
    let aliases = aliases.lock().unwrap();
    let patches = patches.lock().unwrap();
    let mut unused = Vec::new();
    for a in config
        .aliases
        .iter()
        .enumerate()
        .filter(|(i, _)| !aliases.contains(i))
        .map(|(_, a)| a)
    {
        unused.push(format!("alias of {:?} in {}", a.specifier, a.importer));
    }
    for p in config
        .patches
        .iter()
        .enumerate()
        .filter(|(i, _)| !patches.contains(i))
        .map(|(_, p)| p)
    {
        unused.push(format!("patch of `{}` in {}", p.name, p.file));
    }
    if unused.is_empty() {
        return Ok(());
    }
    Err(BuildError::Other(format!(
        "build-config.json entries that matched nothing in the build: {}",
        unused.join("; ")
    )))
}
