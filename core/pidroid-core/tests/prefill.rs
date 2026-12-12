//! The prefilled cache (Phase 7 Task 9): what the APK build writes on the host is what the phone would
//! build, byte for byte. The phone's path is the real one (the converter child runs Rolldown, a runtime
//! child compiles with QuickJS and evaluates `describeDerived()`); the host's is `jsbuild::prefill`
//! (Rolldown and the engine in process). If the two ever differ (a QuickJS flag, a Rolldown setting only
//! one side has), this test finds it.
//!
//! Needs `pidroid-convert` and `pidroid-runtime` built (the latter with
//! `cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks`) and the base
//! (`npm run build` in runtime-js). With `PIDROID_REQUIRE_REAL_TREE=1` a missing base fails the test.

#![cfg(all(feature = "test-hooks", feature = "convert-child"))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pidroid_bundle::Tree;
use pidroid_core::convert::ChildRunner;
use pidroid_core::jsbuild::prefill::prefill;
use pidroid_core::jsbuild::{
    load_effective, BytecodeCache, PipelineEnv, RuntimeCompiler, QUICKJS_VERSION,
};
use pidroid_core::runtime::RuntimeLimits;
use pidroid_core::runtime_child::{DesktopSpawner, RemoteFactory};

fn base_dir() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/base");
    if dir.join("build-config.json").is_file() {
        return Some(dir);
    }
    let why = "runtime-js/dist/base is absent (run `npm run build` in runtime-js)";
    assert_ne!(
        std::env::var("PIDROID_REQUIRE_REAL_TREE").as_deref(),
        Ok("1"),
        "{why}"
    );
    eprintln!("SKIPPED: {why}");
    None
}

/// Every file under `dir`: relative path to bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if e.file_type().unwrap().is_dir() {
                walk(&e.path(), &child, out);
            } else {
                out.insert(child, std::fs::read(e.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, "", &mut out);
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn prefill_equals_a_phone_build() {
    let Some(base) = base_dir() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let tree = Tree::from_dir(&base, None).unwrap();

    // The phone's path: the converter child, a runtime child's compile and describe, the cache.
    let phone_cache = Arc::new(BytecodeCache::open(&tmp.path().join("phone-cache")).unwrap());
    let env = PipelineEnv {
        converter: Arc::new(ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert"))),
        compiler: Arc::new(RuntimeCompiler {
            factory: Arc::new(RemoteFactory::new(Arc::new(
                DesktopSpawner::beside_current_exe(),
            ))),
            limits: RuntimeLimits::default(),
        }),
        cache: phone_cache.clone(),
        rolldown: pidroid_bundle::ROLLDOWN_VERSION.into(),
        quickjs: QUICKJS_VERSION.into(),
        interface: pidroid_core::agent::INTERFACE_VERSION,
    };
    let phone = load_effective(&env, &tree, |_| {})
        .await
        .expect("the phone's build");

    // The host's path.
    let out = tmp.path().join("out");
    let done = prefill(&base, &out).await.expect("the prefill");
    assert!(done.changed);
    assert_eq!(done.dir, out.join("base-cache"));
    assert_eq!(done.key, phone.key, "the same CacheKey");

    // The same files, byte for byte: bytecode, derived.json and index.json (so the same hashes).
    let host_files = files(&done.dir.join(done.key.dir_name()));
    let phone_files = files(&phone_cache.entry_dir(&phone.key));
    assert_eq!(
        host_files.keys().collect::<Vec<_>>(),
        phone_files.keys().collect::<Vec<_>>()
    );
    for (name, bytes) in &phone_files {
        assert!(
            &host_files[name] == bytes,
            "{name} differs between the prefill and a phone build"
        );
    }
    assert!(host_files.contains_key("derived.json") && host_files.contains_key("entry.qbc"));
    // The cache reads it back as the phone's build.
    let host_cache = BytecodeCache::open(&done.dir).unwrap();
    let hit = host_cache
        .get(&phone.key)
        .expect("the prefilled entry is a hit");
    assert!(
        hit.entry == phone.entry && hit.chunks == phone.chunks && hit.derived == *phone.derived
    );
    // Only the base's entry (and the layout's `version`) is in the directory.
    assert_eq!(std::fs::read_dir(&done.dir).unwrap().count(), 2);

    // A second prefill of the same tree changes nothing (so Cargo does not rebuild for it).
    let before = files(&done.dir);
    let again = prefill(&base, &out).await.expect("the second prefill");
    assert!(!again.changed && again.key == done.key);
    assert!(files(&done.dir) == before);
}
