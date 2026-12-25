//! The prefilled bytecode cache: the APK build runs the phone's own loading path on the host,
//! so a fresh install's first boot is a cache hit.
//!
//! [`prefill`] is [`load_effective`](super::pipeline::load_effective) itself, with the two processes of the phone
//! replaced by their in-process forms: [`HostConverter`] runs [`pidroid_bundle::build_agent`] (the converter's own
//! call) and [`RuntimeCompiler`] runs on [`QuickJsFactory`] (the engine the runtime child links, so `compile_modules`,
//! the same flags, and the same `describeDerived()` evaluation and [`Derived::compute`](super::Derived::compute)).
//! The cache key is the one the phone computes for the same files (`CacheKey` of the tree's hash, the Rolldown and
//! QuickJS versions and the interface version), and the entry is written by [`BytecodeCache::put`], so the result is
//! `base-cache/`, laid out exactly as `<data>/js/cache`. `tests/prefill.rs` checks that a phone-path build (the
//! converter and runtime child processes) gives the same key, bytecode and `derived.json`.
//!
//! pidroid-bundle cannot do this itself: [`Derived::compute`](super::Derived::compute) and the cache are
//! pidroid-core's (the registry checks and the tool-view checks are the core's code), and pidroid-bundle must never
//! depend on pidroid-core. So the host tool is this module and the `pidroid-prefill` binary. Rolldown and the engine
//! come with `convert-child` and `in-process-runtime`, neither of which the Android builds turn on: nothing here is in
//! a release library.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use pidroid_bundle::{BuildOutput, Tree};
use pidroid_runtime::runtime::{QuickJsFactory, RuntimeLimits};

use super::cache::{BytecodeCache, CacheKey};
use super::pipeline::{load_effective, PipelineEnv, RuntimeCompiler};
use super::source::QUICKJS_VERSION;
use crate::convert::{BundleError, ConvertError, Converter};

/// The directory `prefill` writes under its output directory, and the archive holds.
pub const OUT_NAME: &str = super::source::BASE_CACHE_DIR;

/// A [`Converter`] that builds in this process: what the converter child does for a `Bundle` op, without the
/// child. Answers bundles only.
pub struct HostConverter;

impl Converter for HostConverter {
    fn run(
        &self,
        op: pidroid_convert_wire::Op,
        _: &[u8],
        _: usize,
        _: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        Err(ConvertError::Failed(format!(
            "HostConverter answers bundles only, not {op:?}"
        )))
    }

    fn bundle(&self, tree_tar: &[u8], _: Duration) -> Result<BuildOutput, BundleError> {
        let tar = tree_tar.to_vec();
        // `build_agent` blocks on a runtime of its own, so it runs on a plain thread.
        std::thread::spawn(move || {
            let tree = Tree::from_tar(&tar).map_err(|e| BundleError::Refused(e.to_string()))?;
            pidroid_bundle::build_agent(&tree).map_err(|e| BundleError::Refused(e.to_string()))
        })
        .join()
        .unwrap_or_else(|_| Err(BundleError::Unavailable("the build panicked".into())))
    }
}

/// What a prefill made.
#[derive(Debug)]
pub struct Prefilled {
    /// The key of the entry (what the phone computes for `base_dir`'s files).
    pub key: CacheKey,
    /// `<out_dir>/base-cache`.
    pub dir: PathBuf,
    /// Whether the directory's files changed. An unchanged one is left alone, mtimes included, so a Cargo
    /// build that embeds it does not run again for nothing.
    pub changed: bool,
}

/// Builds `base_dir` (the base as `runtime-js/scripts/pack-source.mjs` writes it: `src/`, `node_modules/` and
/// `build-config.json`, exactly the files the phone unpacks, so the tree's hash is the phone's) and writes its
/// cache entry as `<out_dir>/base-cache/`, replacing what was there.
pub async fn prefill(base_dir: &Path, out_dir: &Path) -> Result<Prefilled, String> {
    let tree = Tree::from_dir(base_dir, None)
        .map_err(|e| format!("cannot read {}: {e}", base_dir.display()))?;
    if !tree.files.contains_key("build-config.json") {
        return Err(format!(
            "{} is not a base (no build-config.json): run `npm run build` in runtime-js",
            base_dir.display()
        ));
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let staging = out_dir.join(format!("{OUT_NAME}.new"));
    let target = out_dir.join(OUT_NAME);
    let _ = std::fs::remove_dir_all(&staging);
    let cache =
        Arc::new(BytecodeCache::open(&staging).map_err(|e| format!("{}: {e}", staging.display()))?);
    let env = PipelineEnv {
        converter: Arc::new(HostConverter),
        compiler: Arc::new(RuntimeCompiler {
            factory: Arc::new(QuickJsFactory),
            limits: RuntimeLimits::default(),
        }),
        cache: cache.clone(),
        rolldown: pidroid_bundle::ROLLDOWN_VERSION.to_string(),
        quickjs: QUICKJS_VERSION.to_string(),
        interface: pidroid_runtime::bundle::INTERFACE_VERSION,
    };
    let loaded = load_effective(&env, &tree, |_| {})
        .await
        .map_err(|e| e.to_string())?;
    // A load goes on when the cache cannot be written; a prefill is only that write.
    if cache.get(&loaded.key).is_none() {
        return Err(format!("the build was not cached in {}", staging.display()));
    }
    // Only this build's entry (and the cache's `version`) is there.
    let changed = match (files_of(&staging), files_of(&target)) {
        (Ok(new), Ok(old)) if new == old => false,
        (Ok(_), _) => true,
        (Err(e), _) => return Err(e),
    };
    if changed {
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target)
            .map_err(|e| format!("{} -> {}: {e}", staging.display(), target.display()))?;
    } else {
        let _ = std::fs::remove_dir_all(&staging);
    }
    Ok(Prefilled {
        key: loaded.key,
        dir: target,
        changed,
    })
}

/// Every file under `dir` by relative path, with its bytes.
fn files_of(dir: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if entry.file_type()?.is_dir() {
                walk(&entry.path(), &child, out)?;
            } else {
                out.insert(child, std::fs::read(entry.path())?);
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    match walk(dir, "", &mut out) {
        Ok(()) => Ok(out),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}
