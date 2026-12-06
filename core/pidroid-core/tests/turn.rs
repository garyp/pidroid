//! A headless Anthropic turn through Pi Durable, against a mocked SSE server (Task 8).

mod common;

use common::within;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    builtin_rows, config_without_key, keyed_row, row_models, test_cipher, test_config, TEST_KEY,
};
use pidroid_core::agent::{store_provider_key, Agent, AgentConfig, AgentError};
use pidroid_core::models::AgentChoice;
use pidroid_core::providers::{builtin, builtin_binding};
use pidroid_core::runtime::{
    AgentRuntime, HostTable, ModuleSource, QuickJsFactory, RuntimeError, RuntimeFactory,
    RuntimeLimits,
};
use pidroid_core::secrets::SecretError;
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("fixtures/anthropic_hello.sse");

/// The fixture as one `Chunk` per SSE event, then `End`.
fn hello_script() -> Vec<Step> {
    let mut steps: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    assert_eq!(steps.len(), 7, "fixture has 7 events");
    steps.push(Step::End);
    steps
}

async fn hello_server() -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![hello_script()])]).await
}

/// [`test_config`]: the key comes from the `SecretStore`, stored as [`TEST_KEY`].
fn config(dir: &std::path::Path, server: &ScriptedServer) -> AgentConfig {
    test_config(dir, &server.origin())
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[tokio::test]
async fn turn_completes() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let t0 = Instant::now();
    let agent = within("start", Agent::start(config(dir.path(), &server)))
        .await
        .unwrap();
    let booted = t0.elapsed();
    let t1 = Instant::now();
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    eprintln!("boot {booted:?}, turn {:?}", t1.elapsed());

    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );

    let reqs = server.requests();
    assert_eq!(reqs.len(), 1, "one model request");
    assert_eq!(reqs[0].path, "/v1/messages");
    let key: Vec<&str> = reqs[0]
        .headers
        .iter()
        .filter(|(k, _)| k == "x-api-key")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(key, vec![TEST_KEY]);
}

#[tokio::test]
async fn submit_idempotent() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let agent = within("start", Agent::start(config(dir.path(), &server)))
        .await
        .unwrap();
    within("submit 1", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    within("submit 2", agent.submit("hello", "r1", None))
        .await
        .unwrap();

    let transcript = within("transcript", agent.transcript()).await.unwrap();
    let users = transcript.iter().filter(|(r, _)| r == "user").count();
    assert_eq!(users, 1, "{transcript:?}");
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    assert_eq!(server.requests().len(), 1, "one model request");
}

#[tokio::test]
async fn missing_secret() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let res = Agent::start(config_without_key(dir.path(), &server.origin())).await;
    assert!(
        matches!(&res, Err(AgentError::MissingSecret)),
        "{:?}",
        res.err()
    );
    assert!(server.requests().is_empty());
}

/// Every config the debug APK builds (`jni/mod.rs`, `jni/debug.rs`) starts from
/// `AgentConfig::new`, so it must keep the shipped `/resources` fsync even in a `test-hooks`
/// build; only the desktop tests' helpers opt out to save the second per start.
#[test]
fn resources_sync_skipped_only_by_desktop_test_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let shipped = AgentConfig::new(dir.path().to_path_buf(), test_cipher(dir.path()));
    assert!(
        !shipped.debug_skip_resources_sync,
        "AgentConfig::new must fsync /resources"
    );
    let desktop = config_without_key(dir.path(), "http://127.0.0.1:1");
    assert!(
        desktop.debug_skip_resources_sync,
        "desktop test helpers skip the fsync"
    );
}

#[tokio::test]
async fn non_loopback_rewrite_refused() {
    let dir = tempfile::tempdir().unwrap();
    for target in [
        "http://example.com",
        "https://10.0.0.1:8443",
        "http://127.0.0.2",
    ] {
        let mut cfg = AgentConfig::new(dir.path().to_path_buf(), test_cipher(dir.path()));
        cfg.origin_rewrites = vec![("https://api.example.com".into(), target.into())];
        let res = Agent::start(cfg).await;
        assert!(
            matches!(res, Err(AgentError::OriginRewriteNotLoopback(_))),
            "{target}: {:?}",
            res.err()
        );
    }
    for target in ["http://localhost:1", "http://[::1]:1"] {
        let mut cfg = AgentConfig::new(dir.path().to_path_buf(), test_cipher(dir.path()));
        cfg.origin_rewrites = vec![("https://api.example.com".into(), target.into())];
        let res = Agent::start(cfg).await;
        // Accepted as loopback, so only the (later) missing-secret check refuses it.
        assert!(matches!(res, Err(AgentError::MissingSecret)), "{target}");
    }
}

#[tokio::test]
async fn whitespace_key_is_missing() {
    let Some(row) = keyed_row() else { return };
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_without_key(dir.path(), &server.origin());
    // A key with a line break is no header value: the store refuses it.
    let res = store_provider_key(dir.path(), cfg.cipher.clone(), &row.id, " \t\n");
    assert!(
        matches!(res, Err(AgentError::Secret(SecretError::InvalidBinding(_)))),
        "{res:?}"
    );
    // A blank one is stored, but start treats it as missing.
    store_provider_key(dir.path(), cfg.cipher.clone(), &row.id, "  ").unwrap();
    let res = Agent::start(cfg).await;
    assert!(
        matches!(res, Err(AgentError::MissingSecret)),
        "{:?}",
        res.err()
    );
}

/// A process killed mid-turn: the reopened agent reports the recovered task's restart before
/// `resume()`, and `resume()` then finishes the turn.
#[tokio::test]
async fn restart_count_after_drop_mid_turn() {
    let mut stalled: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .take(3)
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    stalled.push(Step::Sleep(Duration::from_secs(600)));
    let server = ScriptedServer::start(vec![("/v1/messages", vec![stalled, hello_script()])]).await;
    let dir = tempfile::tempdir().unwrap();

    let agent = std::sync::Arc::new(
        within("start 1", Agent::start(config(dir.path(), &server)))
            .await
            .unwrap(),
    );
    assert_eq!(agent.restart_count().await.unwrap(), 0);
    let a = agent.clone();
    let turn = tokio::spawn(async move { a.submit("hello", "r1", None).await });
    within("model request", async {
        while server.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // Let the first deltas arrive, then kill: every handle to the runtime goes away.
    tokio::time::sleep(Duration::from_millis(200)).await;
    turn.abort();
    let _ = turn.await;
    drop(agent);

    // The dropped runtime's thread holds the data-directory lock until it has exited, as a
    // killed process holds it until it is gone; start again once it is released.
    let agent = within("start 2", async {
        loop {
            match Agent::start(config(dir.path(), &server)).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res,
            }
        }
    })
    .await
    .unwrap();
    let restarts = agent.restart_count().await.unwrap();
    assert!(restarts >= 1, "restart_count before resume = {restarts}");
    within("resume", agent.resume()).await.unwrap();
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    assert_eq!(server.requests().len(), 2);
}

/// Spec §14 probe: does discarding the runtime (and reopening the harness in a fresh one) inside
/// a live agent count toward Durable's restart count, as a process death does? Prints the
/// count; asserts only that the agent recovers and the turn then completes once.
#[tokio::test]
async fn runtime_restart_counts() {
    let mut stalled: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .take(3)
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    stalled.push(Step::Sleep(Duration::from_secs(600)));
    let server = ScriptedServer::start(vec![("/v1/messages", vec![stalled, hello_script()])]).await;
    let dir = tempfile::tempdir().unwrap();

    let agent = std::sync::Arc::new(
        within("start", Agent::start(config(dir.path(), &server)))
            .await
            .unwrap(),
    );
    let a = agent.clone();
    let turn = tokio::spawn(async move { a.submit("hello", "r1", None).await });
    within("model request", async {
        while server.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // Longer than Durable's 1000 ms `persistWithinMs`, so the partial stream is committed.
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let t0 = Instant::now();
    let reboot = within("poison", agent.debug_poison_runtime())
        .await
        .unwrap();
    // The first includes the 2 s CPU slice the busy loop must exhaust.
    eprintln!(
        "busy loop + reboot {:?}; poison to rebooted {reboot:?}",
        t0.elapsed()
    );
    let res = within("in-flight submit", turn).await.unwrap();
    assert!(
        matches!(res, Err(AgentError::RuntimeRestarted)),
        "in-flight submit: {res:?}"
    );

    let restarts = within("restart_count", agent.restart_count())
        .await
        .unwrap();
    println!("RESTART_PROBE={restarts}");
    eprintln!("RESTART_PROBE={restarts}");

    within("resume", agent.resume()).await.unwrap();
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    assert_eq!(server.requests().len(), 2);
}

/// Lets the first runtime spawn through, then holds the next one until released: a restart
/// is then deterministically under way (between closing the old runtime and booting the new).
struct GatedFactory {
    spawned: AtomicUsize,
    /// Notified when the gated spawn starts waiting.
    entered: tokio::sync::Notify,
    release: Mutex<mpsc::Receiver<()>>,
}

impl RuntimeFactory for GatedFactory {
    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        if self.spawned.fetch_add(1, Ordering::SeqCst) == 1 {
            self.entered.notify_one();
            let _ = self.release.lock().unwrap().recv();
        }
        QuickJsFactory.spawn(limits, host, modules)
    }
}

/// A caller dropped in the middle of a runtime restart must not leave a half-built runtime
/// behind: the restart still finishes, the next call runs on the fresh runtime (it does not
/// see the old one poisoned), and the interrupted turn then resumes once.
#[tokio::test]
async fn restart_survives_cancelled_caller() {
    let mut stalled: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .take(3)
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    stalled.push(Step::Sleep(Duration::from_secs(600)));
    let server = ScriptedServer::start(vec![("/v1/messages", vec![stalled, hello_script()])]).await;
    let dir = tempfile::tempdir().unwrap();
    let (release, gate) = mpsc::channel();
    let factory = Arc::new(GatedFactory {
        spawned: AtomicUsize::new(0),
        entered: tokio::sync::Notify::new(),
        release: Mutex::new(gate),
    });
    let mut cfg = config(dir.path(), &server);
    cfg.runtime_factory = factory.clone();
    let agent = Arc::new(within("start", Agent::start(cfg)).await.unwrap());
    let a = agent.clone();
    let turn = tokio::spawn(async move { a.submit("hello", "r1", None).await });
    within("model request", async {
        while server.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // Drop the submit's Rust caller (its JS turn keeps running), so no other caller is left
    // to notice the poisoned runtime and redo an abandoned restart.
    turn.abort();
    let _ = turn.await;

    // Drop the poisoning caller once its restart is blocked spawning the fresh runtime.
    within("restart under way", async {
        tokio::select! {
            res = agent.debug_poison_runtime() => panic!("restart finished before the cancel: {res:?}"),
            () = factory.entered.notified() => {}
        }
    })
    .await;
    release.send(()).unwrap();

    // Waits for the restart task, then runs on the fresh runtime.
    let restarts = within("restart_count", agent.restart_count())
        .await
        .expect("next call runs on the restarted runtime");
    assert!(restarts >= 1, "restart_count = {restarts}");
    assert_eq!(factory.spawned.load(Ordering::SeqCst), 2, "one restart");
    within("resume", agent.resume()).await.unwrap();
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    assert_eq!(server.requests().len(), 2);
}

/// The same mocked turn, booted from the build-time bytecode and from the embedded source,
/// gives the same transcript.
#[tokio::test]
async fn boot_from_source_and_bytecode_agree() {
    let mut transcripts = Vec::new();
    for from_source in [false, true] {
        let server = hello_server().await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config(dir.path(), &server);
        cfg.debug_boot_from_source = from_source;
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        within("submit", agent.submit("hello", "r1", None))
            .await
            .unwrap();
        transcripts.push(within("transcript", agent.transcript()).await.unwrap());
        within("close", agent.close()).await.unwrap();
    }
    assert_eq!(
        transcripts[0],
        pairs(&[("user", "hello"), ("assistant", "Hello there.")])
    );
    assert_eq!(transcripts[0], transcripts[1]);
}

/// C21, Decision 8: no provider is required. With only one shipped row's key stored (each row in
/// turn, a fresh data directory each), the agent boots and a turn reaches that row's mock with
/// the key in one of the row's header slots; with no key stored it does not start.
#[tokio::test]
async fn boot_gate_any_stored_key() {
    for row in builtin_rows() {
        let b = builtin(&row.id).expect("a shipped row");
        let slots = builtin_binding(b).expect("a keyed row").auths;
        // Any path: the mock answers 404 for paths it has no script for, after recording them.
        let server = ScriptedServer::start(vec![]).await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_without_key(dir.path(), &server.origin());
        cfg.retry_base_delay_ms = Some(1);
        let res = Agent::start(cfg.clone()).await;
        assert!(
            matches!(res, Err(AgentError::MissingSecret)),
            "{}: {:?}",
            row.id,
            res.err()
        );
        store_provider_key(dir.path(), cfg.cipher.clone(), &row.id, TEST_KEY).unwrap();
        let agent = within("start", Agent::start(cfg)).await.unwrap_or_else(|e| {
            panic!("{}: {e}", row.id);
        });
        // No default is stored (C5): the conversation starts on a pick of the row's first model.
        let pick = AgentChoice {
            provider: row.id.clone(),
            model_id: row_models(&row.id).remove(0).id,
            thinking_level: "off".into(),
        };
        let conv = within("new", agent.create_conversation(Some(&pick)))
            .await
            .unwrap_or_else(|e| panic!("{}: {e}", row.id));
        // The mock's 404 fails the turn; only its request matters here.
        let _ = within("submit", agent.submit("hello", "r1", Some(&conv))).await;
        within("close", agent.close()).await.unwrap();
        let reqs = server.requests();
        assert!(!reqs.is_empty(), "{}: no request reached the mock", row.id);
        for r in &reqs {
            let keyed = slots.iter().any(|s| {
                r.headers
                    .contains(&(s.header.clone(), format!("{}{TEST_KEY}", s.prefix)))
            });
            assert!(keyed, "{}: no key in a slot: {:?}", row.id, r.headers);
            assert!(
                !format!("{:?}", r.headers).contains("pidroid-secret:"),
                "{}: a placeholder was sent",
                row.id
            );
        }
    }
}
