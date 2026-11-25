//! JNI entry points for the Android spike app (`app.pidroid.spike.Native`, Task 11).
//!
//! Each call blocks the calling (background) Java thread on one shared multi-thread tokio
//! runtime and returns a JSON string; failures are reported in the JSON (`errors`/`error`)
//! rather than thrown, so the app can always log a result.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ::jni::errors::ThrowRuntimeExAndDefault;
use ::jni::objects::{JObject, JString};
use ::jni::refs::Reference;
use ::jni::EnvUnowned;
use serde_json::{json, Value};

use crate::agent::{store_provider_key, Agent, AgentConfig, AgentError};
use crate::runtime::{RuntimeHandle, RuntimeLimits};
use crate::storage::SqliteHost;

/// Cold boots measured by `runSpike`.
const BOOTS: usize = 5;
/// Turns in one conversation against the mock.
const MOCK_TURNS: usize = 10;
/// Text the in-app mock recognises in stall mode: the first request carrying it stops for 10 s
/// after its first text delta (`MockServer.STALL_MARKER` in Kotlin).
#[cfg(feature = "test-hooks")]
const STALL_MARKER: &str = "pidroid-stall-once";
/// Time from submitting the stalled turn to poisoning the runtime: enough for the request to
/// reach the mock and for Durable to commit the first delta (`persistWithinMs` is 1000 ms).
#[cfg(feature = "test-hooks")]
const STALL_LEAD: Duration = Duration::from_millis(2500);
/// What the mock fixture (`anthropic_hello.sse`) answers.
const MOCK_REPLY: &str = "Hello there.";
/// Ceiling on any single agent call, so a hang shows up as an error instead of a stuck app.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
const CONFORMANCE_TIMEOUT: Duration = Duration::from_secs(600);

fn tokio_rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("pidroid-tokio")
            .build()
            .expect("tokio runtime")
    })
}

/// `String runSpike(String dataDir, String? mockOrigin, String apiKey)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_spike_Native_runSpike<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    data_dir: JString<'caller>,
    mock_origin: JString<'caller>,
    api_key: JString<'caller>,
) -> JString<'caller> {
    crate::init_android_logging();
    unowned_env
        .with_env(|env| -> Result<_, ::jni::errors::Error> {
            let data_dir = PathBuf::from(data_dir.try_to_string(env)?);
            let mock_origin = if mock_origin.is_null() {
                None
            } else {
                Some(mock_origin.try_to_string(env)?)
            };
            let api_key = api_key.try_to_string(env)?;
            let out = tokio_rt().block_on(run_spike(&data_dir, mock_origin, api_key));
            JString::from_str(env, out.to_string())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `String runStorageConformance(String dataDir, String conformanceSource)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_spike_Native_runStorageConformance<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    data_dir: JString<'caller>,
    source: JString<'caller>,
) -> JString<'caller> {
    crate::init_android_logging();
    unowned_env
        .with_env(|env| -> Result<_, ::jni::errors::Error> {
            let data_dir = PathBuf::from(data_dir.try_to_string(env)?);
            let source = source.try_to_string(env)?;
            let out = tokio_rt()
                .block_on(run_conformance(&data_dir, source))
                .unwrap_or_else(|e| json!({ "error": e }).to_string());
            JString::from_str(env, out)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1e6).round() / 1e3
}

/// Removes and recreates `dir`, so nothing from an earlier run is reused.
fn fresh_dir(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

async fn within<T>(
    what: &str,
    f: impl std::future::Future<Output = Result<T, AgentError>>,
) -> Result<T, String> {
    match tokio::time::timeout(CALL_TIMEOUT, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(format!("{what}: {e}")),
        Err(_) => Err(format!("{what}: no result within {CALL_TIMEOUT:?}")),
    }
}

/// Stores `api_key` as the provider's secret in `dir` (sealed by a `FileKeyCipher` in
/// `<dir>/keys`: ruling P6, until plan 1b's Keystore cipher) and starts an agent there.
async fn start(
    dir: &Path,
    mock_origin: &Option<String>,
    api_key: &str,
) -> Result<Agent, AgentError> {
    let cipher = Arc::new(crate::secrets::FileKeyCipher::open_or_create(
        &dir.join("keys"),
    )?);
    let mut cfg = AgentConfig::new(dir.to_path_buf(), cipher);
    if !api_key.is_empty() {
        store_provider_key(dir, cfg.cipher.clone(), &cfg.provider, api_key)?;
    }
    if let Some(to) = mock_origin {
        cfg.origin_rewrites = vec![(cfg.provider.origin.clone(), to.clone())];
    }
    // Fast retries only against the in-app mock; real runs keep Durable's default.
    cfg.retry_base_delay_ms = mock_origin.is_some().then_some(100);
    Agent::start(cfg).await
}

/// Cold boots, then turns in one conversation, then (against the mock only) a turn whose
/// runtime is poisoned mid-stream and resumed.
///
/// With `mock_origin` `None` the agent talks to the real Anthropic API with `api_key`: one
/// turn is made and the kill/resume phase (which needs the mock's stall mode) is skipped.
async fn run_spike(data_dir: &Path, mock_origin: Option<String>, api_key: String) -> Value {
    let mut errors: Vec<String> = Vec::new();
    let real = mock_origin.is_none();

    let mut boot_ms = Vec::new();
    for i in 0..BOOTS {
        let dir = data_dir.join(format!("boot-{i}"));
        if let Err(e) = fresh_dir(&dir) {
            errors.push(e);
            continue;
        }
        let t0 = Instant::now();
        match within("start", start(&dir, &mock_origin, &api_key)).await {
            Ok(agent) => {
                let took = t0.elapsed();
                log::info!("cold boot {i}: {took:?}");
                boot_ms.push(ms(took));
                drop(agent);
            }
            Err(e) => errors.push(format!("boot {i}: {e}")),
        }
        // Let the dropped runtime's thread wind down before the next measurement.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    let turns = if real { 1 } else { MOCK_TURNS };
    let (turn_ms, turn_ok, assistant_text) =
        match run_turns(data_dir, &mock_origin, &api_key, turns).await {
            Ok(r) => r,
            Err(e) => {
                errors.push(e);
                (Vec::new(), false, None)
            }
        };

    let mut out = json!({
        "mode": if real { "real" } else { "mock" },
        "bootMs": boot_ms,
        "turnOverheadMs": turn_ms,
        "turnOk": turn_ok,
    });
    if real {
        out["killResumeOk"] = json!(false);
        out["killResumeSkipped"] = json!("needs the mock's stall mode");
        out["assistantText"] =
            json!(assistant_text.map(|t| t.chars().take(200).collect::<String>()));
    } else {
        match kill_resume(data_dir, &mock_origin, &api_key).await {
            Ok(detail) => {
                out["killResumeOk"] = json!(true);
                out["killResume"] = detail;
            }
            Err(e) => {
                out["killResumeOk"] = json!(false);
                errors.push(e);
            }
        }
    }
    out["errors"] = json!(errors);
    out
}

/// `turns` turns in one fresh conversation. Returns each turn's wall time, whether every turn
/// succeeded with the expected transcript, and the last assistant text.
async fn run_turns(
    data_dir: &Path,
    mock_origin: &Option<String>,
    api_key: &str,
    turns: usize,
) -> Result<(Vec<f64>, bool, Option<String>), String> {
    let dir = data_dir.join("turns");
    fresh_dir(&dir)?;
    let agent = within("start", start(&dir, mock_origin, api_key)).await?;
    let mut times = Vec::new();
    for i in 0..turns {
        let t0 = Instant::now();
        within(
            &format!("turn {i}"),
            agent.submit(&format!("hello {i}"), &format!("turn-{i}")),
        )
        .await?;
        let took = t0.elapsed();
        log::info!("turn {i}: {took:?}");
        times.push(ms(took));
    }
    let transcript = within("transcript", agent.transcript()).await?;
    let mut ok = transcript.len() == 2 * turns;
    for (i, pair) in transcript.chunks(2).enumerate() {
        let user_ok = pair[0] == ("user".to_string(), format!("hello {i}"));
        let reply_ok = match pair.get(1) {
            Some((role, text)) if role == "assistant" => {
                if mock_origin.is_some() {
                    text == MOCK_REPLY
                } else {
                    !text.trim().is_empty()
                }
            }
            _ => false,
        };
        ok &= user_ok && reply_ok;
    }
    if !ok {
        log::warn!("unexpected transcript: {transcript:?}");
    }
    let last = transcript
        .iter()
        .rev()
        .find(|(r, _)| r == "assistant")
        .map(|(_, t)| t.clone());
    Ok((times, ok, last))
}

/// A turn against the stalling mock whose runtime is poisoned mid-stream: the in-flight submit
/// must end with `RuntimeRestarted`, and `resume` must then finish the turn once.
#[cfg(not(feature = "test-hooks"))]
async fn kill_resume(_: &Path, _: &Option<String>, _: &str) -> Result<Value, String> {
    Err("kill/resume needs a build with the test-hooks feature".into())
}

#[cfg(feature = "test-hooks")]
async fn kill_resume(
    data_dir: &Path,
    mock_origin: &Option<String>,
    api_key: &str,
) -> Result<Value, String> {
    let dir = data_dir.join("kill-resume");
    fresh_dir(&dir)?;
    let agent = Arc::new(within("start", start(&dir, mock_origin, api_key)).await?);
    let a = agent.clone();
    let turn = tokio::spawn(async move { a.submit(STALL_MARKER, "kill-resume-1").await });
    tokio::time::sleep(STALL_LEAD).await;
    if turn.is_finished() {
        return Err("kill/resume: the turn finished before the poison (no stall?)".into());
    }

    let t0 = Instant::now();
    let reboot = within("poison", agent.debug_poison_runtime()).await?;
    let poison_total = t0.elapsed();
    log::info!("busy loop + reboot {poison_total:?}; poison to rebooted {reboot:?}");
    let inflight = tokio::time::timeout(CALL_TIMEOUT, turn)
        .await
        .map_err(|_| "kill/resume: in-flight submit did not end".to_string())?
        .map_err(|e| format!("kill/resume: submit task: {e}"))?;
    if !matches!(inflight, Err(AgentError::RuntimeRestarted)) {
        return Err(format!(
            "kill/resume: in-flight submit gave {inflight:?}, not RuntimeRestarted"
        ));
    }
    let restarts = within("restart_count", agent.restart_count()).await?;
    let t1 = Instant::now();
    within("resume", agent.resume()).await?;
    let resume_took = t1.elapsed();
    let transcript = within("transcript", agent.transcript()).await?;
    let want = vec![
        ("user".to_string(), STALL_MARKER.to_string()),
        ("assistant".to_string(), MOCK_REPLY.to_string()),
    ];
    if transcript != want {
        return Err(format!("kill/resume: transcript {transcript:?}"));
    }
    Ok(json!({
        "busyLoopPlusRebootMs": ms(poison_total),
        "poisonToRebootedMs": ms(reboot),
        "restartCount": restarts,
        "resumeMs": ms(resume_took),
    }))
}

/// Pi Durable's storage conformance suite over the host SQLite facade, as in the
/// `storage_conformance` test. Returns the suite's JSON (`{passed, failed}`) plus `ms`.
async fn run_conformance(data_dir: &Path, source: String) -> Result<String, String> {
    let dir = data_dir.join("conformance");
    fresh_dir(&dir)?;
    let limits = RuntimeLimits::default();
    let cpu = crate::runtime::CpuAccount::new(&limits);
    let audit = crate::policy::PolicyStore::open(&data_dir.join("conformance-policy.db"))
        .map_err(|e| format!("policy store: {e}"))?;
    let host = Arc::new(SqliteHost::new(dir, cpu.clone(), audit)).host_fns();
    let rt = tokio::task::spawn_blocking(move || RuntimeHandle::spawn_with_cpu(limits, host, cpu))
        .await
        .map_err(|e| format!("runtime start: {e}"))?
        .map_err(|e| format!("runtime start: {e}"))?;
    let t0 = Instant::now();
    let res = async {
        rt.load_module("conformance", source)
            .await
            .map_err(|e| format!("load: {e}"))?;
        let out = tokio::time::timeout(
            CONFORMANCE_TIMEOUT,
            rt.call("conformance", "runStorageConformance", "[]".into()),
        )
        .await
        .map_err(|_| format!("no result within {CONFORMANCE_TIMEOUT:?}"))?
        .map_err(|e| format!("run: {e}"))?;
        let mut v: Value = serde_json::from_str(&out).map_err(|e| format!("result: {e}"))?;
        v["ms"] = json!(ms(t0.elapsed()));
        Ok(v.to_string())
    }
    .await;
    rt.shutdown().await;
    res
}
