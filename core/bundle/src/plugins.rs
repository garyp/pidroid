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
use rolldown_fs::{FileSystem, OxcResolverFileSystem};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};

use crate::config::BuildConfig;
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

pub(crate) fn refuse(sink: &ErrorSink, err: BuildError) -> anyhow::Error {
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

/// `patches`: the text replacements in dependencies' files (build-config.json). The build fails when a file it
/// loads does not hold a patch's text exactly once, so an edit to that file cannot drop a patch unnoticed. A patch
/// whose file is not loaded does nothing; tests of the patched behaviour cover a file that moves.
#[derive(Debug)]
pub struct SourcePatches {
    pub config: Arc<BuildConfig>,
    pub fs: TreeFs,
    pub errors: ErrorSink,
}

impl Plugin for SourcePatches {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("source-patches")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Load
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let Some(file) = rel(args.id) else {
            return Ok(None);
        };
        let mut patches = self
            .config
            .patches
            .iter()
            .filter(|p| p.file == file)
            .peekable();
        if patches.peek().is_none() {
            return Ok(None);
        }
        let mut code = self.fs.read_to_string(Path::new(args.id))?;
        for patch in patches {
            if code.matches(&patch.find).count() != 1 {
                return Err(refuse(
                    &self.errors,
                    BuildError::Other(format!(
                        "{file} no longer holds the text a patch in build-config.json replaces: {:?}",
                        patch.find
                    )),
                ));
            }
            code = code.replacen(&patch.find, &patch.replace, 1);
        }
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
