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

/// The first build's gate (Phase 7 spec): under 20 s, with a progress screen.
const COLD_GATE: Duration = Duration::from_secs(20);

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
    assert!(cold < COLD_GATE, "the first build took {cold:?}");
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
    println!("JS_BOOT prefilled_ms={}", t.elapsed().as_millis());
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
