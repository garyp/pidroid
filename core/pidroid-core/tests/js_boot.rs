//! The one loading path end to end, with the real converter child (Rolldown) and the real runtime
//! child (QuickJS): a first boot builds PiDroid's JavaScript on this machine, a second boot of
//! the same data dir finds the bytecode in the cache and never starts the converter.
//!
//! Needs `pidroid-convert` and `pidroid-runtime` built (the latter with
//! `cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks`).

#![cfg(all(feature = "test-hooks", feature = "convert-child"))]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use pidroid_core::agent::Agent;
use pidroid_core::convert::ChildRunner;
use pidroid_core::jsbuild::JsStatus;
use pidroid_core::runtime_child::{DesktopSpawner, RemoteFactory};

/// A sanity ceiling only. The first build's real gate (Phase 7 spec: under 20 s, with a progress screen) is for a release
/// build on the emulator at the end of the phase; a debug host binary under parallel test load measures nothing about
/// it (it once took 21.6 s here). The time is printed (`JS_BOOT cold_ms`) for reading.
const COLD_CEILING: Duration = Duration::from_secs(60);

fn config(dir: &std::path::Path, converter: &str) -> pidroid_core::agent::AgentConfig {
    let mut cfg = common::test_config(dir, "http://127.0.0.1:9");
    cfg.debug_js_pipeline = None;
    cfg.converter = Arc::new(ChildRunner::new(converter));
    cfg.runtime_factory = Arc::new(RemoteFactory::new(Arc::new(
        DesktopSpawner::beside_current_exe(),
    )));
    cfg
}

#[tokio::test(flavor = "multi_thread")]
async fn cold_build_then_cached_boot() {
    let dir = tempfile::tempdir().unwrap();
    // A fresh install is a hit (the prefilled entry); this one must build.
    common::without_prefilled_cache(dir.path());

    // Cold: nothing cached, so the converter and a compile child run.
    let cfg = config(dir.path(), env!("CARGO_BIN_EXE_pidroid-convert"));
    let status = cfg.js_status.clone();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut rx = status.watch();
    let log = seen.clone();
    let watcher = tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            log.lock().unwrap().push(rx.borrow().clone());
        }
    });
    let t = Instant::now();
    let agent = Agent::start(cfg).await.expect("the cold boot");
    let cold = t.elapsed();
    agent.close().await.unwrap();
    watcher.abort();
    println!("JS_BOOT cold_ms={}", cold.as_millis());
    assert!(cold < COLD_CEILING, "the first build took {cold:?}");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|s| matches!(s, JsStatus::Building(_))),
        "the build reported progress: {:?}",
        seen.lock().unwrap()
    );
    assert_eq!(status.get(), JsStatus::Idle);

    // Cached: a converter that cannot start proves the hit never asks for it.
    let cfg = config(dir.path(), "/nonexistent/pidroid-convert");
    let t = Instant::now();
    let agent = Agent::start(cfg).await.expect("the cached boot");
    let cached = t.elapsed();
    agent.close().await.unwrap();
    println!("JS_BOOT cached_ms={}", cached.as_millis());
    assert!(
        cached < cold,
        "the cached boot ({cached:?}) is faster than the cold one ({cold:?})"
    );
}

/// A fresh install's first boot finds the prefilled cache entry the APK carries: a converter and a runtime child that
/// cannot start prove nothing is built (the compile child is not needed either: the bytecode is loaded, which the
/// runtime child does, so only the converter is missing).
#[tokio::test(flavor = "multi_thread")]
async fn fresh_install_boots_from_the_prefilled_cache() {
    let dir = tempfile::tempdir().unwrap();
    // The install first, timed: unpack (gunzip, write and sync the base's files) and the seed (a move). The boot below
    // then finds the base installed, so its time is the rest: the cache hit, the runtime child, the harness.
    let t = Instant::now();
    let base = pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    println!("JS_BOOT install_base_ms={}", t.elapsed().as_millis());
    let t = Instant::now();
    let tree = base.load_tree().unwrap();
    println!("JS_BOOT load_tree_ms={}", t.elapsed().as_millis());
    let t = Instant::now();
    let key = pidroid_core::jsbuild::CacheKey {
        tree_hash: pidroid_bundle::tree_hash(&tree),
        rolldown: pidroid_bundle::ROLLDOWN_VERSION.into(),
        quickjs: base.manifest.quickjs.clone(),
        interface: pidroid_core::agent::INTERFACE_VERSION,
    };
    let cache = pidroid_core::jsbuild::BytecodeCache::open(&dir.path().join("js/cache")).unwrap();
    println!("JS_BOOT tree_hash_ms={}", t.elapsed().as_millis());
    let t = Instant::now();
    assert!(cache.get(&key).is_some(), "the seeded entry is a hit");
    println!("JS_BOOT cache_get_verify_ms={}", t.elapsed().as_millis());
    drop(cache);

    let cfg = config(dir.path(), "/nonexistent/pidroid-convert");
    let status = cfg.js_status.clone();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut rx = status.watch();
    let log = seen.clone();
    let watcher = tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            log.lock().unwrap().push(rx.borrow().clone());
        }
    });
    let t = Instant::now();
    let agent = Agent::start(cfg)
        .await
        .expect("a fresh install's first boot");
    println!("JS_BOOT prefilled_boot_ms={}", t.elapsed().as_millis());
    println!(
        "JS_BOOT phases={:?}",
        pidroid_core::agent::debug_boot_phases()
    );
    agent.close().await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    watcher.abort();
    assert_eq!(status.get(), JsStatus::Idle);
    // Only the cache check was ever reported: no bundling, no compiling.
    assert!(
        seen.lock().unwrap().iter().all(|s| matches!(
            s,
            JsStatus::Idle | JsStatus::Building(pidroid_core::jsbuild::Phase::Checking)
        )),
        "{:?}",
        seen.lock().unwrap()
    );
}

/// A base file damaged on disk is repaired from the app, and the boot that needs a build succeeds: the build reads the
/// verified base, so it is never built (or cached) from the damaged bytes.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_base_is_reinstalled_and_the_boot_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let base = pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let (first, _) = base.manifest.files.iter().next().unwrap();
    let file = base.dir.join(first);
    let original = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"// damaged\n").unwrap();
    // No prefilled entry: the boot builds, which reads the base.
    common::without_prefilled_cache(dir.path());
    let cfg = config(dir.path(), env!("CARGO_BIN_EXE_pidroid-convert"));
    let agent = Agent::start(cfg).await.expect("a boot with a damaged base");
    agent.close().await.unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        original,
        "the base was reinstalled"
    );
}
