//! JNI entry points for the Android app (`app.pidroid.core.Native`).
//!
//! One [`Core`] per process: a tokio runtime and the [`App`]. `Native.init` installs it once
//! (`Core.init` in Kotlin calls it from `Application.onCreate`); every other call uses it.
//! Calls return JSON strings; failures are reported in the JSON (`error`), never thrown, so
//! the app can always show a result. Upcalls into Kotlin are in [`bridge`].
//!
//! Never call into `Native` from inside an upcall (a `HostBridge` method) or from a thread of
//! the core's tokio runtime: the blocking entries `block_on` that runtime, which panics there
//! (or deadlocks on a lock the caller holds), and no entry catches a panic (no
//! `catch_unwind`), so it aborts the process. Kotlin calls in from its own threads only.

mod bridge;
#[cfg(feature = "test-hooks")]
mod debug;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ::jni::errors::ThrowRuntimeExAndDefault;
use ::jni::objects::{JObject, JString};
use ::jni::EnvUnowned;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::agent::{AgentConfig, SubmitOutcome};
use crate::anytype::{trusted_certs, AnytypeHost, AnytypeLink};
use crate::app::{App, AppConfig, AppError, AppStatus};
use crate::broker::SystemClock;
use crate::export::{self, ExportError, RestoreConfirm, RestoreSummary};
use crate::runtime_child::ProcessSandbox;
use crate::secrets::{FileKeyCipher, SecretCipher};
use crate::trusted_supervisor::{self, Supervisor};
use crate::ui::Answer;
use bridge::AndroidBridge;

/// The Keystore alias of the key that wraps the data key (`keys/secret.key`).
const WRAP_ALIAS: &str = "pidroid-secrets-wrap-v1";
/// The close bound on Android: the restore path waits this long, then exits anyway.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(15);

struct Core {
    rt: tokio::runtime::Runtime,
    app: Arc<App>,
    /// The bridge the cipher and the app use; the self-tests probe the Keystore through it.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    bridge: Arc<AndroidBridge>,
    /// The debug build's in-app mock provider, if init was given one.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    mock_origin: Option<String>,
    /// The agent's sandbox (`AgentConfig::sandbox`): the self-tests read the last job's child
    /// pid from it (`extTests`).
    #[cfg(feature = "test-hooks")]
    sandbox: Arc<ProcessSandbox>,
    /// The debug build's runtime factory (Phase 4 Tasks 11, 12): the isolated `RuntimeService`
    /// child, as the release build, until the `selectRuntime` op picks in process for the
    /// runtimes started after it.
    #[cfg(feature = "test-hooks")]
    runtimes: Arc<crate::perf::SwitchFactory>,
    /// The Anytype link (`AgentConfig::anytype`): `Native.anytypeLost` reports to it.
    anytype: Arc<AnytypeLink>,
    /// Keeps the trusted process (`trusted_supervisor`), in a build that runs one.
    trusted: Option<Arc<Supervisor>>,
}

static CORE: OnceLock<Core> = OnceLock::new();
/// Serializes `init`; holds the last init failure, reported by `status` while no core runs.
static INIT: Mutex<Option<String>> = Mutex::new(None);

/// Runs `f` inside a JNI entry point and returns its string to Java. A JNI failure (not a
/// core failure: those are in the JSON) becomes a `RuntimeException`. A panic is not caught
/// and aborts the process: never enter from an upcall or a tokio thread (module doc).
fn entry<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    f: impl FnOnce(&mut ::jni::Env<'caller>) -> Result<String, ::jni::errors::Error>,
) -> JString<'caller> {
    crate::init_android_logging();
    unowned_env
        .with_env(|env| -> Result<_, ::jni::errors::Error> {
            let out = f(env)?;
            JString::from_str(env, out)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

fn error_json(e: impl std::fmt::Display) -> String {
    json!({ "error": e.to_string() }).to_string()
}

/// `{"status","error"?,"plan":{"service","wakelockMs","alarmAtMs"}|null,"bootMs"}`; a plan's
/// absent wakelock or alarm is `null`.
fn status_json(app: &App, status: &AppStatus) -> String {
    let mut v = json!({
        "status": status.name(),
        "plan": app.last_plan().map(|p| json!({
            "service": p.service,
            "wakelockMs": p.wakelock_ms,
            "alarmAtMs": p.alarm_at_ms,
        })),
        "bootMs": app.boot_ms(),
    });
    if let AppStatus::Failed(e) = status {
        v["error"] = json!(e);
    }
    v.to_string()
}

/// The status while no core is installed: init has not run, or failed.
fn no_core_json(error: Option<&str>) -> String {
    json!({
        "status": "failed",
        "error": error.unwrap_or("the core is not initialized"),
        "plan": Value::Null,
        "bootMs": Value::Null,
    })
    .to_string()
}

/// The test web pages' origin in the debug build: rewritten to the in-app mock with the
/// provider's (`test_support::mock_provider` serves them under `/page/`).
const MOCK_PAGE_ORIGIN: &str = "http://page.test";

/// The test MCP server's origin in the debug build (journeys J32–J33): rewritten to the in-app
/// mock too (`test_support::mock_provider` serves `/mcp` and `/mcp-down`).
const MOCK_MCP_ORIGIN: &str = "http://mcp.test";

/// The OAuth-protected test MCP server's origin in the debug build (Phase 5, journeys J48–J49):
/// rewritten to the in-app mock too (`test_support::mock_provider` serves `/mcp-oauth` and its
/// protected-resource metadata).
const MOCK_MCP_OAUTH_ORIGIN: &str = "https://mcp.test";

/// The test MCP authorization server's origin in the debug build: rewritten to the in-app mock too
/// (`test_support::mock_provider` serves its metadata, `/oauth/register`, `/oauth/authorize` and
/// `/oauth/token`).
const MOCK_AS_ORIGIN: &str = "https://as.test";

/// A custom provider's origin for the debug build's journeys: rewritten to the in-app mock too
/// (`test_support::mock_provider` answers every API on it, and `GET /v1/models` for Fetch models).
const MOCK_LLM_ORIGIN: &str = "http://llm.test";

/// A site and its subdomain, rewritten to the mock too, for the "site and subdomains" journey
/// (`test_support::mock_provider` redirects `example.com`'s `/page/sub.html` to `www.example.com`): unlike
/// `.test`, `example.com` is a registrable domain under the Public Suffix List.
const MOCK_SUBDOMAIN_ORIGINS: [&str; 2] = ["http://example.com", "http://www.example.com"];

/// Every shipped built-in provider's origin, and every sign-in method's authorize and token
/// origin ([`crate::providers::auth_origins`]), rewritten to the debug build's mock `to`, each
/// once: the mock model answers for every row, none being the debug build's own (C21), and the
/// mock OAuth server stands in for every sign-in (C9).
pub(crate) fn builtin_mock_rewrites(to: &str) -> Vec<(String, String)> {
    let mut origins: Vec<String> = crate::providers::builtin_origins()
        .map(str::to_string)
        .collect();
    for o in crate::providers::auth_origins() {
        if !origins.contains(&o) {
            origins.push(o);
        }
    }
    origins.into_iter().map(|o| (o, to.to_string())).collect()
}

/// `{"dataDir","cacheDir","noBackupDir","paused","mockOrigin"?,"anytypeTestPin"?,"githubMockOrigin"?}`.
/// `anytypeTestPin` and `githubMockOrigin` exist in a test-hooks build only, so any other build
/// refuses a config that carries one (preflight F12), and its library holds neither name
/// (`scripts/release-check.sh` checks).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InitConfig {
    data_dir: PathBuf,
    /// The app's cache directory: Rust stages surface media in its `media/`.
    cache_dir: PathBuf,
    /// The app's `noBackupFilesDir`, which Android does not purge: Kotlin stages picked files in
    /// its `attachments-staging/` (F3).
    no_backup_dir: PathBuf,
    paused: bool,
    mock_origin: Option<String>,
    /// The debug APK's own signing certificate (SHA-256, hex; Decision 7): added to the Anytype
    /// pins, so the in-APK fake bridge is trusted.
    #[cfg(feature = "test-hooks")]
    anytype_test_pin: Option<String>,
    /// A loopback mock that stands in for GitHub, for device checks without an account.
    #[cfg(feature = "test-hooks")]
    github_mock_origin: Option<String>,
}

/// github.com's two origins rewritten to `to`. Egress honours only a loopback target.
#[cfg(feature = "test-hooks")]
fn github_mock_rewrites(to: &str) -> [(String, String); 2] {
    ["https://api.github.com", "https://github.com"]
        .map(|origin| (origin.to_string(), to.to_string()))
}

/// Installs the core unless one runs (then returns its status). Opens the key file on the
/// calling thread (one Keystore unwrap, or a wrap on first run), spawns `App::start` and
/// returns at once. A cipher failure installs nothing and reports `failed`.
fn init(
    env: &mut ::jni::Env,
    config: &str,
    host: &JObject,
) -> Result<String, ::jni::errors::Error> {
    let mut last_error = INIT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(core) = CORE.get() {
        return Ok(status_json(&core.app, &core.app.status()));
    }
    let failed = |last_error: &mut Option<String>, e: String| {
        log::error!("core init failed: {e}");
        log::info!("core status=failed");
        let out = no_core_json(Some(&e));
        crate::ui::api::set_init_failure(e.clone());
        *last_error = Some(e);
        out
    };
    let cfg: InitConfig = match serde_json::from_str(config) {
        Ok(c) => c,
        Err(e) => return Ok(failed(&mut last_error, format!("init config: {e}"))),
    };
    let bridge = match AndroidBridge::new(env, host, WRAP_ALIAS) {
        Ok(b) => Arc::new(b),
        Err(e) => {
            // Clear any pending exception, so the failure is reported in the JSON rather
            // than thrown out of `Application.onCreate`.
            env.exception_clear();
            return Ok(failed(&mut last_error, format!("host bridge: {e}")));
        }
    };
    let keys = cfg.data_dir.join("keys");
    let cipher = match FileKeyCipher::open_or_create(&keys, bridge.as_ref()) {
        Ok(c) => c,
        Err(e) => return Ok(failed(&mut last_error, e.to_string())),
    };
    log_key_file(&keys);
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("pidroid-tokio")
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return Ok(failed(&mut last_error, format!("tokio runtime: {e}"))),
    };
    let mut agent = AgentConfig::new(cfg.data_dir, Arc::new(cipher));
    agent.close_timeout = CLOSE_TIMEOUT;
    // On device every build, the debug APK's `test-hooks` one included, fsyncs `/resources`.
    #[cfg(feature = "test-hooks")]
    {
        agent.debug_skip_resources_sync = false;
        agent.debug_skip_source_repo = false;
    }
    agent.clock = Arc::new(SystemClock);
    // `/shared`: the trees the user picked, through the Storage Access Framework.
    agent.shared = Some(bridge.clone());
    // HTML to text and image prepare: the isolated `ConvertService` process (convert.rs).
    agent.converter = bridge.clone();
    // Codemode scripts: each in a fresh isolated `CodemodeService` process (codemode.rs).
    agent.codemode_spawner = Arc::new(bridge.codemode_spawner());
    // Extensions' tests: each sandbox job in a fresh isolated `RuntimeService` process
    // (runtime_child, Phase 4 Task 7).
    let sandbox = Arc::new(ProcessSandbox::new(Arc::new(bridge.runtime_spawner())));
    agent.sandbox = sandbox.clone();
    // The agent's runtime: in an isolated `RuntimeService` process (`ChildKind::Runtime`, one
    // bound per runtime generation and unbound at its discard; Phase 4 Task 12). The debug build
    // can run it in process too, chosen by the `selectRuntime` op (Task 11).
    let remote = crate::runtime_child::RemoteFactory::new(Arc::new(bridge.runtime_spawner()));
    #[cfg(feature = "test-hooks")]
    let runtimes = Arc::new(crate::perf::SwitchFactory::new(Arc::new(remote)));
    #[cfg(feature = "test-hooks")]
    {
        agent.runtime_factory = runtimes.clone();
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        agent.runtime_factory = Arc::new(remote);
    }
    // `pidroid:device`: share sheets and agent notifications (DeviceProvider.kt).
    agent.device = Some(bridge.clone());
    // Anytype's MCP server through its bridge (Kotlin's `AnytypeHost`). Rust passes the pins on
    // every find; the debug APK adds its own certificate's (Decision 7).
    #[cfg(feature = "test-hooks")]
    let test_pin = cfg.anytype_test_pin.as_deref();
    #[cfg(not(feature = "test-hooks"))]
    let test_pin: Option<&str> = None;
    agent.anytype = AnytypeLink::new(
        Some(bridge.clone() as Arc<dyn AnytypeHost>),
        agent.mcp.clone(),
        trusted_certs(test_pin),
    );
    let anytype = agent.anytype.clone();
    // Surface media are staged in `<cacheDir>/media/` (media.rs).
    agent.cache_dir = cfg.cache_dir.clone();
    if let Some(to) = cfg.mock_origin.clone() {
        // Only a test-hooks build honours a rewrite; any other build fails at start. The test
        // web pages' origins go to the mock too (it serves them under `/page/`), so the debug
        // build's `web_fetch` journeys run through the real egress without the network, and so
        // does the test MCP server's (`/mcp`, the MCP journeys).
        // Every shipped built-in's origin (C21: no provider is the debug build's own).
        agent.origin_rewrites = builtin_mock_rewrites(&to);
        agent.origin_rewrites.extend([
            (MOCK_PAGE_ORIGIN.to_string(), to.clone()),
            (MOCK_MCP_ORIGIN.to_string(), to.clone()),
            (MOCK_MCP_OAUTH_ORIGIN.to_string(), to.clone()),
            (MOCK_AS_ORIGIN.to_string(), to.clone()),
            (MOCK_LLM_ORIGIN.to_string(), to.clone()),
        ]);
        agent.origin_rewrites.extend(
            MOCK_SUBDOMAIN_ORIGINS
                .iter()
                .map(|origin| (origin.to_string(), to.clone())),
        );
        agent.retry_base_delay_ms = Some(100);
    }
    #[cfg(feature = "test-hooks")]
    if let Some(to) = cfg.github_mock_origin.as_deref() {
        agent.origin_rewrites.extend(github_mock_rewrites(to));
    }
    // The debug APK's agent has the test-only tools (`debug_count`, `debug_image`), so a
    // self-test's codemode script still finds them after a process restart (plan 2c Task 11,
    // `codemode_kill_replay`). The device build has no test hooks.
    #[cfg(feature = "test-hooks")]
    {
        agent.debug_tools = true;
    }
    // The trusted process, started once the first boot returns, or, while the user has stopped
    // PiDroid, once the app is opened; nothing waits on it.
    let trusted = trusted_supervisor::ENABLED.then(|| {
        Arc::new(Supervisor::new(
            Arc::new(bridge.trusted()),
            trusted_supervisor::record::path(&agent.data_dir),
            trusted_supervisor::Timing::default(),
        ))
    });
    let paused = cfg.paused;
    let mut app_cfg = AppConfig::new(agent, bridge.clone());
    app_cfg.attachments_staging = Some(cfg.no_backup_dir.join(crate::ui::attachments::STAGING_DIR));
    app_cfg.export_staging = Some(cfg.cache_dir.join(crate::ui::export_md::EXPORT_STAGING_DIR));
    // The debug APK signs in to the mock with the client id it requires; SIWC keeps its own
    // port 1455 there (`port: None`), as a release build does (Decision 5, F4).
    #[cfg(feature = "test-hooks")]
    {
        app_cfg.debug_sign_in = Some(crate::app::DebugSignIn {
            client_id: Some("pidroid-test-client".into()),
            port: None,
            timeout: None,
        });
        // The heartbeat alarm comes ~10 s after a kill (`kill_resume_via_alarm`), not ~60 s. The
        // 4 s tick re-arms it well inside that, so it still fires only when the process died.
        app_cfg.heartbeat_ms = 10_000;
        app_cfg.tick = Duration::from_secs(4);
    }
    let app = App::new(app_cfg);
    // The Flutter UI's bridge (frb) reaches this App, on this runtime, from Dart (R3).
    crate::ui::api::attach(app.clone(), rt.handle().clone());
    let starting = app.clone();
    let after_start = trusted.clone();
    rt.spawn(async move {
        starting.start(paused).await;
        if let (Some(trusted), false) = (after_start, paused) {
            trusted.begin();
        }
    });
    let status = if paused {
        AppStatus::Paused
    } else {
        AppStatus::Starting
    };
    let out = status_json(&app, &status);
    *last_error = None;
    let core = Core {
        rt,
        app,
        bridge,
        mock_origin: cfg.mock_origin,
        #[cfg(feature = "test-hooks")]
        sandbox,
        #[cfg(feature = "test-hooks")]
        runtimes,
        anytype,
        trusted,
    };
    if CORE.set(core).is_err() {
        unreachable!("CORE is set only under INIT");
    }
    Ok(out)
}

/// Logs the key file's format and wrapper kind bytes (never the key): only those two bytes
/// are read, through the same `O_NOFOLLOW` private open as the key.
fn log_key_file(keys: &std::path::Path) {
    match crate::secrets::key_file_head(keys) {
        Ok(Some([format, kind])) => log::info!("keys/secret.key format={format} kind={kind}"),
        other => log::warn!("keys/secret.key: unexpected head {other:?}"),
    }
}

fn with_core(f: impl FnOnce(&Core) -> String) -> String {
    match CORE.get() {
        Some(core) => f(core),
        None => {
            let last = INIT.lock().unwrap_or_else(|e| e.into_inner());
            no_core_json(last.as_deref())
        }
    }
}

/// `String init(String configJson, HostBridge bridge)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_init<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    config: JString<'caller>,
    bridge: JObject<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let config = config.try_to_string(env)?;
        init(env, &config, &bridge)
    })
}

/// `String status()`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_status<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |_| {
        Ok(with_core(|core| status_json(&core.app, &core.app.status())))
    })
}

/// `String appOpened()`: spawns `App::app_opened` and returns the current status at once.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_appOpened<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |_| {
        Ok(with_core(|core| {
            let app = core.app.clone();
            let trusted = core.trusted.clone();
            core.rt.spawn(async move {
                app.app_opened().await;
                if let Some(trusted) = trusted {
                    trusted.begin();
                }
            });
            status_json(&core.app, &core.app.status())
        }))
    })
}

/// `void anytypeLost(String pkg)`: the Anytype bridge app `pkg` lost its binding (Kotlin's
/// death watch, on the main thread): [`AnytypeLink::lost`], spawned on the core's runtime so the
/// caller never waits (preflight F7). Returns at once; any thread but an upcall's.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_anytypeLost<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    pkg: JString<'caller>,
) {
    crate::init_android_logging();
    unowned_env
        .with_env(|env| -> Result<(), ::jni::errors::Error> {
            let pkg = pkg.try_to_string(env)?;
            match CORE.get() {
                Some(core) => {
                    log::info!("anytype: {pkg} lost its binding");
                    let link = core.anytype.clone();
                    core.rt.spawn(async move { link.lost(&pkg) });
                }
                None => log::warn!("anytypeLost: the core is not initialized"),
            }
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `String keepGoing()`: the awake cap's **Keep going** action (its receiver checked the
/// unlock). Spawns [`App::keep_going`] and returns the current status at once.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_keepGoing<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |_| {
        Ok(with_core(|core| {
            let app = core.app.clone();
            core.rt.spawn(async move { app.keep_going().await });
            status_json(&core.app, &core.app.status())
        }))
    })
}

/// `void uiVisible(boolean visible)`: the app process entered or left the foreground
/// (`ProcessLifecycleOwner`); [`App::set_ui_visible`]. Returns at once; any thread but an
/// upcall's.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_uiVisible<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    visible: ::jni::sys::jboolean,
) {
    crate::init_android_logging();
    unowned_env
        .with_env(|_| -> Result<(), ::jni::errors::Error> {
            match CORE.get() {
                Some(core) => {
                    core.app.set_ui_visible(visible);
                    if let Some(trusted) = &core.trusted {
                        trusted.ui_visible(visible);
                    }
                }
                None => log::warn!("uiVisible: the core is not initialized"),
            }
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `void alarm()`: the heartbeat alarm fired. [`App::alarm`] spawns a resume (unless paused,
/// or before `App::start`, which wakes the agent itself) and returns at once. Without a core
/// nothing here could apply a plan, so `PlatformReceiver` never calls this then: it turns
/// everything off itself (`Waker.apply`) and starts no service.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_alarm<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
) {
    crate::init_android_logging();
    unowned_env
        .with_env(|_| -> Result<(), ::jni::errors::Error> {
            match CORE.get() {
                Some(core) => core.app.alarm(),
                None => log::warn!("alarm: the core is not initialized"),
            }
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `String setProviderKey(String key)`: blocks until the key is stored (and the agent booted
/// if it was not running); returns the status JSON or `{"error"}`. Never logs the key. Interim
/// until plan 2g Task 8: the alphabetically first shipped row's key (no row is named, C21).
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_setProviderKey<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    key: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let key = Zeroizing::new(key.try_to_string(env)?);
        Ok(with_core(|core| {
            let Some(row) = crate::ui::providers::interim_provider() else {
                return error_json(crate::app::AppError::Invalid(
                    "no built-in provider ships".into(),
                ));
            };
            match core.rt.block_on(core.app.set_provider_key(row.id, &key)) {
                Ok(status) => status_json(&core.app, &status),
                Err(e) => error_json(e),
            }
        }))
    })
}

/// `String submit(String text, String requestId)`: blocks until the turn settles;
/// `{"outcome":"answered|parked"}` or `{"error"}`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_submit<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    text: JString<'caller>,
    request_id: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let text = text.try_to_string(env)?;
        let request_id = request_id.try_to_string(env)?;
        Ok(with_core(|core| {
            match core.rt.block_on(core.app.submit(&text, &request_id)) {
                Ok(SubmitOutcome::Answered) => json!({ "outcome": "answered" }).to_string(),
                Ok(SubmitOutcome::Parked) => json!({ "outcome": "parked" }).to_string(),
                Ok(SubmitOutcome::Dropped) => json!({ "outcome": "dropped" }).to_string(),
                Ok(SubmitOutcome::Withdrawn) => json!({ "outcome": "withdrawn" }).to_string(),
                Ok(SubmitOutcome::Interrupted) => json!({ "outcome": "interrupted" }).to_string(),
                Err(e) => error_json(e),
            }
        }))
    })
}

/// `String importAttachment(String kind, String conversationId, String name, String src)`:
/// [`App::import_attachment`] (`kind` `attachments`, the only kind: share-in is deferred; the
/// conversation it belongs to; the staged file `src`, the provider's display name `name`).
/// `{"path"}` (the VFS path) or `{"error","message","notRunning"?}`; on an error the caller
/// deletes `src`. Blocks.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_importAttachment<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    kind: JString<'caller>,
    conversation_id: JString<'caller>,
    name: JString<'caller>,
    src: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let kind = kind.try_to_string(env)?;
        let conversation = conversation_id.try_to_string(env)?;
        let name = name.try_to_string(env)?;
        let src = PathBuf::from(src.try_to_string(env)?);
        Ok(with_core(|core| {
            match core.rt.block_on(
                core.app
                    .import_attachment(&kind, &conversation, &name, &src),
            ) {
                Ok(path) => json!({ "path": path }).to_string(),
                Err(e) => app_error_json(&e),
            }
        }))
    })
}

/// `{"error","message","notRunning"?}`: `message` is [`AppError::user_message`], the text the
/// UI shows; `notRunning` when the agent is not running (the UI asks the user to open the app
/// with a key first).
fn app_error_json(e: &AppError) -> String {
    let mut v = json!({ "error": e.to_string(), "message": e.user_message() });
    if matches!(e, AppError::NotRunning(_)) {
        v["notRunning"] = json!(true);
    }
    v.to_string()
}

/// `String answerApproval(String id, boolean allow, String scope)`: the user's answer from an
/// approval notification's action ([`App::answer_ask`]); `scope` is `once`, `1h`,
/// `always` or `site-1h` (allow only; [`crate::ui::notification_answer`]). `{"ok":true}`,
/// or `{"error","code"}` with the UI's error code (`already_answered` when the approval was
/// answered already, which the caller treats as done). Blocks.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_answerApproval<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    id: JString<'caller>,
    allow: ::jni::sys::jboolean,
    scope: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let id = id.try_to_string(env)?;
        let scope = scope.try_to_string(env)?;
        Ok(with_core(|core| answer_approval(core, &id, allow, &scope)))
    })
}

fn answer_approval(core: &Core, id: &str, allow: bool, scope: &str) -> String {
    let answer = match crate::ui::notification_answer(allow, scope) {
        Ok(answer) => answer,
        Err(e) => return json!({ "error": e, "code": "invalid" }).to_string(),
    };
    match core
        .rt
        .block_on(core.app.answer_ask(id, Answer::Approval(answer)))
    {
        Ok(()) => json!({ "ok": true }).to_string(),
        Err(e) => {
            let e = crate::ui::api::UiError::from(e);
            json!({ "error": e.message, "code": e.code }).to_string()
        }
    }
}

/// `String addSharedTree(String name)`: the user picked tree `name` (already registered by
/// `SafTrees.add`): [`App::add_shared_tree`], which decides whether the name is fresh.
/// `{"id"}` or `{"error","message","notRunning"?}`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_addSharedTree<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    name: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let name = name.try_to_string(env)?;
        Ok(with_core(|core| {
            match core.rt.block_on(core.app.add_shared_tree(&name)) {
                Ok(id) => json!({ "id": id }).to_string(),
                Err(e) => app_error_json(&e),
            }
        }))
    })
}

/// `String forgetSharedTree(String name)`: [`App::forget_shared_tree`].
/// `{"revoked"}` or `{"error","message","notRunning"?}`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_forgetSharedTree<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    name: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let name = name.try_to_string(env)?;
        Ok(with_core(|core| {
            match core.rt.block_on(core.app.forget_shared_tree(&name)) {
                Ok(n) => json!({ "revoked": n }).to_string(),
                Err(e) => app_error_json(&e),
            }
        }))
    })
}

/// `{"databases","files","bytes"}`.
fn export_json(s: &crate::export::ExportSummary) -> String {
    json!({ "databases": s.databases, "files": s.files, "bytes": s.bytes }).to_string()
}

/// A failed inspect or restore: `{"error": <Display>, "message": <user_message>}`; the trusted
/// UI shows `message`, `error` is for logs.
fn export_error_json(e: &ExportError) -> String {
    json!({ "error": e.to_string(), "message": e.user_message() }).to_string()
}

fn parse_parts(json: &str) -> Option<export::Parts> {
    let ids: Vec<String> = serde_json::from_str(json).ok()?;
    ids.iter().map(|id| export::Part::parse(id)).collect()
}

/// `{"databases","files","grants":[{"verb","path","sentence","mode"}],"digest"}`: what a restore
/// brings back (the trusted card's data) and the archive's SHA-256 (hex), which the restore
/// must be confirmed with.
fn restore_json(s: &RestoreSummary) -> String {
    let grants: Vec<Value> = s
        .grants_restored
        .iter()
        .map(|g| {
            json!({
                "verb": g.verb.as_str(),
                "path": g.path.to_string(),
                "sentence": crate::broker::card::grant_sentence(g),
                "mode": format!("{:?}", g.mode).to_lowercase(),
            })
        })
        .collect();
    let extensions: Vec<Value> = s
        .extensions
        .iter()
        .map(|e| json!({"name": e.name, "version": e.version, "active": e.active}))
        .collect();
    json!({
        "databases": s.databases,
        "files": s.files,
        "grants": grants,
        "digest": s.digest,
        "extensions": extensions,
        "keys": s.keys,
        "userFiles": s.user_files,
        "conversations": s.conversations,
        "skills": s.skills,
        "overlay": s.overlay,
        "instructions": s.instructions,
        "providers": s.providers,
        "mcpServers": s.mcp_servers,
        "defaultModel": s.default_model,
        "limits": json!({
            "dailyRequests": s.limits.daily_requests,
            "dailyBytes": s.limits.daily_bytes,
        }),
    })
    .to_string()
}

/// `String exportTo(String path, String passphrase, boolean includeKeys)`: [`App::export_with`] (the agent must run).
/// `{"databases","files","bytes"}` or `{"error","message","notRunning"?}` (`message`: the
/// readable text). Blocks.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_exportTo<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    path: JString<'caller>,
    passphrase: JString<'caller>,
    include_keys: ::jni::sys::jboolean,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let path = PathBuf::from(path.try_to_string(env)?);
        let passphrase = Zeroizing::new(passphrase.try_to_string(env)?);
        Ok(with_core(|core| {
            match core
                .rt
                .block_on(core.app.export_with(&path, &passphrase, include_keys))
            {
                Ok(s) => export_json(&s),
                Err(e) => app_error_json(&e),
            }
        }))
    })
}

/// `String shutdown()`: [`App::shutdown`], bounded by the close timeout (15 s), before the
/// process exits for a restore. The status JSON, or `{"error"}` (the caller exits anyway).
/// Blocks.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_shutdown<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |_| {
        Ok(with_core(|core| {
            match core.rt.block_on(core.app.shutdown()) {
                Ok(()) => status_json(&core.app, &core.app.status()),
                Err(e) => error_json(e),
            }
        }))
    })
}

/// `String inspectArchive(String archive, String passphrase)`: [`export::inspect_archive`],
/// staged in a private directory under `$TMPDIR` (the app's cache dir); no core needed.
/// [`restore_json`] (with the archive's `digest`) or `{"error","message"}`. Blocks.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_inspectArchive<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    archive: JString<'caller>,
    passphrase: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let archive = PathBuf::from(archive.try_to_string(env)?);
        let passphrase = Zeroizing::new(passphrase.try_to_string(env)?);
        Ok(match export::inspect_archive(&archive, &passphrase) {
            Ok(s) => restore_json(&s),
            Err(e) => export_error_json(&e),
        })
    })
}

/// `String restore(HostBridge host, String dataDir, String archive, String passphrase, String digest,
/// String parts)` (`parts`: a JSON array of [`export::Part`] ids):
/// [`export::restore_with_keys`] (the user confirmed "Replace all data" for the inspection whose
/// `digest` this is; a changed archive fails `ArchiveChanged`). Run only in the `:restore` process, after the main
/// process exited; takes the data dir lock, so it fails `Locked` while an agent runs there.
/// The device cipher (`host` unwraps its key) is opened only for an archive with keys. [`restore_json`] or `{"error","message"}`. Blocks.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_core_Native_restore<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    host: JObject<'caller>,
    data_dir: JString<'caller>,
    archive: JString<'caller>,
    passphrase: JString<'caller>,
    digest: JString<'caller>,
    parts: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let data_dir = PathBuf::from(data_dir.try_to_string(env)?);
        let archive = PathBuf::from(archive.try_to_string(env)?);
        let passphrase = Zeroizing::new(passphrase.try_to_string(env)?);
        let confirmed = RestoreConfirm::Digest(digest.try_to_string(env)?);
        let Some(parts) = parse_parts(&parts.try_to_string(env)?) else {
            return Ok(error_json("unknown restore part"));
        };
        let bridge = match AndroidBridge::new(env, &host, WRAP_ALIAS) {
            Ok(b) => Arc::new(b),
            Err(e) => {
                env.exception_clear();
                return Ok(error_json(format!("host bridge: {e}")));
            }
        };
        let cipher = || {
            let cipher = FileKeyCipher::open_or_create(&data_dir.join("keys"), bridge.as_ref())?;
            Ok(Arc::new(cipher) as Arc<dyn SecretCipher>)
        };
        Ok(
            match export::restore_with_keys(
                &data_dir,
                &archive,
                &passphrase,
                confirmed,
                &parts,
                &cipher,
            ) {
                Ok(s) => {
                    log::info!(
                        "restore: {} databases, {} files, {} grants",
                        s.databases.len(),
                        s.files,
                        s.grants_restored.len()
                    );
                    restore_json(&s)
                }
                Err(e) => {
                    log::error!("restore failed: {e}");
                    export_error_json(&e)
                }
            },
        )
    })
}
