//! The headless agent: one runtime running the Pi harness bundle (`runtime-js/dist/agent/`: an
//! entry and lazily loaded chunks, spec C24), with grant-checked egress and SQLite storage under a
//! data directory.
//!
//! Model providers are the built-in table's rows ([`crate::providers`]); no row is special
//! (C21). A provider's API key is the secret `provider-<id>` in the sealed [`SecretStore`]
//! (store it with [`store_provider_key`] before [`Agent::start`]); JS sees only the
//! `pidroid-secret:provider-<id>` placeholder, which [`Egress`] swaps for the key in one of the
//! row's header slots, on the row's model route only. A row with a stored key, and every saved
//! custom provider (`config/providers.json`), is reached through `model:<id>` on its route
//! ([`crate::providers::registry::Registry`]); every other origin needs a `net:` grant. The agent
//! starts only while some provider is usable (a built-in with a key, or a custom provider with a
//! model and its key or none needed: plan 2g Decision 8), and the runtime registers every shipped
//! built-in and saved custom provider ([`Registry::boot_providers`]). A secret changed through
//! [`Agent::secrets`] applies to egress from its next hop (a fetch already under way may finish
//! with the old value); [`Agent::apply_providers`] also tells the runtime (`setProviders`).
//!
//! A runtime that hits a limit is poisoned for good, so the agent replaces it: after any
//! limit or `Poisoned` result it stops the runtime, closes the old SQLite connections (rolling
//! back any open transaction) and egress (aborting in-flight requests), builds fresh ones over
//! the same data directory and boots again, which recovers the interrupted work as a process
//! restart would. Calls that were in flight get [`AgentError::RuntimeRestarted`].
//!
//! The agent's [`DataDir`] (and with it the directory's lock) stays open while the agent or
//! any [`SqliteHost`] over it lives: every storage owner holds an `Arc` of it, so the lock is
//! released only once the last connection owner is gone (after [`Agent::close`], a drop or a
//! failed start), never while an old runtime can still write.
//!
//! The agent opens the trusted [`PolicyStore`] (`policy/policy.db`) once at start; storage and
//! egress of every runtime record their audit events there. The store holds the data directory
//! too, so a [`GrantAdmin`], [`ApprovalChannel`] or [`ModelBudget`] kept after the agent closes
//! keeps the directory locked until it is dropped (a restore cannot swap `policy/` under it).
//!
//! The agent also opens the trusted [`SurfaceStore`] (`db/surfaces.db`, Home's pinned surfaces)
//! once at start ([`Agent::surfaces`]); another stored version fails the start with
//! [`AgentError::Surface`]. The runtime reaches it only through `pidroid:surface`: host function
//! `surface_update` refreshes pinned data ([`SurfaceStore::update_data`]), and `surface_apply`,
//! meant for the a2ui built-in, applies `render_ui`'s updates to pinned copies
//! ([`SurfaceStore::apply_messages`]); both authorize `surface:write`, which is the boundary.
//!
//! Every request to an origin of a model route is counted and capped per local day by the
//! [`ModelBudget`] ([`Agent::budget`]); spend comes from Durable ([`Agent::usage`]).
//!
//! Storage recovery (spec §7.4, see [`crate::diag`]): when Durable reports `storage_failed`, the
//! agent is [`AgentState::Recovering`] and a background task rebuilds its parts as above after
//! [`AgentConfig::storage_backoff`]`[attempt - 1]`. Calls made meanwhile wait for the outcome;
//! once [`AgentState::Terminal`], every call fails with [`AgentError::Terminal`].

use jiff::tz::TimeZone;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{watch, RwLock};

use futures::FutureExt;

use crate::anytype::{trusted_certs, AnytypeHook, AnytypeLink, AnytypeServer};
use crate::app::{provider_check, UnavailableReason};
use crate::awake::AwakeHolds;
use crate::broker::capability::Defaults;
use crate::broker::{
    Answered, ApprovalAnswer, ApprovalChannel, ApprovalId, Broker, Clock, Deliver, GrantAdmin,
    GrantScope, SystemClock,
};
use crate::codemode::{wire, ChildSpawner, CodemodeHost, CodemodeSpawner};
use crate::convert::{ChildRunner, Converter};
use crate::datadir::{DataDir, DataDirError};
use crate::device::{Device, DeviceHost, RateWindows};
pub use crate::diag::AgentState;
use crate::diag::Diag;
use crate::egress::routes::EgressRoutes;
use crate::egress::TokenSource;
use crate::egress::{
    is_loopback_origin, key_note_names, Egress, EgressConfig, EgressSecrets, SecretBinding,
};
use crate::export::{self, ExportError, ExportSummary};
use crate::ext::bundle::{BuildDeps, BuildFail, Staged};
use crate::ext::install::InstallDeps;
use crate::ext::manifest::OLD_STYLE_MARK;
use crate::ext::{
    api_stamp, attributed_ext, ExtError, ExtModules, ExtTests, ExtTools, ExtensionStore,
    ExtensionVersion, KnownExtensions, Snapshot, TestError, TestReport, TranspileCache,
    TranspileError,
};
use crate::gateway::ModelBudget;
use crate::jsbuild::packages::{CheckedEntry, FetchEnv, PackageStore};
use crate::mcp::McpState;
use crate::models::{check_choice, parse_models, read_default, store_default, AgentChoice};
pub use crate::models::{ModelInfo, THINKING_LEVELS};
use crate::policy::{AuditRecord, Notice, NoticeKind, PolicyError, PolicyStore};
use crate::providers::custom::{CustomProvider, CustomStore};
use crate::providers::extension::current_ext_providers;
use crate::providers::registry::Registry;
use crate::providers::{builtin, builtin_binding};
use crate::resources::install_resources;
use crate::runtime::{
    json_host_fn, AgentChunks, AgentRuntime, BundleCode, HostFn, HostTable, Message, ModuleCode,
    RuntimeError, RuntimeFactory, RuntimeLimits, SandboxRuntime, Trust,
};
use crate::runtime_child::{DesktopSpawner, ProcessSandbox, RemoteFactory};
mod skill_fetch;
use crate::secrets::{Credential, CredentialState, SecretCipher, SecretError, SecretStore};
use crate::signin::refresh::Refresher;
use crate::storage::SqliteHost;
use crate::surfaces::{SurfaceError, SurfaceStore, MAX_APPLY_BYTES};
use crate::ui::api::types::{
    UiConversationMatches, UiConversationMeta, UiConversationSearch, UiEntryText, UiTemplate,
};
use crate::ui::conversation::{
    parse_conversations, parse_entry_text, parse_matches, parse_search, valid_conversation_id,
    valid_entry_id, visible_conversation_id, FeedEntry, FeedPage, UiPush, MAX_PUSH_ENTRIES,
};
use crate::ui::inbox::scheduled_body;
use crate::ui_runs::{AnsweredInput, CallKind, RunRecord, RunRequest, RunStarted, StoredRun};
use crate::vfs::{SharedFs, Vfs, WatchBackend};

// The bundle's versions (`DURABLE_VERSION`, `INTERFACE_VERSION`). The bundle's code is
// built on the phone ([`crate::jsbuild`]), never embedded.
pub use pidroid_runtime::bundle::*;

/// Durable's database, opened by the SQLite facade in [`DataDir::db_dir`].
pub const HARNESS_DB: &str = "harness.db";

const MODULE: &str = "agent";

/// The refusal when the loaded JavaScript's `interfaceVersion()` (`js`; `None` if it is no
/// integer) is not this core's [`INTERFACE_VERSION`].
fn interface_refusal(js: Option<u32>) -> String {
    match js {
        Some(n) => format!("this JavaScript speaks interface {n}, but PiDroid {INTERFACE_VERSION}"),
        None => {
            format!("this JavaScript has no interface version, but PiDroid {INTERFACE_VERSION}")
        }
    }
}
/// Calls `module`'s `interfaceVersion()` and refuses the JavaScript unless it is this core's
/// [`INTERFACE_VERSION`]. A call that throws, or an export that is missing, refuses it too (as
/// "no interface version"); a limit or a dead runtime is not a refusal and keeps its own error.
async fn check_interface_version(rt: &dyn AgentRuntime, module: &str) -> Result<(), RuntimeError> {
    let js: Option<u32> = match rt.call(module, "interfaceVersion", "[]".into()).await {
        Ok(js) => serde_json::from_str(&js.json).ok(),
        Err(RuntimeError::Js(_)) => None,
        Err(e) => return Err(e),
    };
    if js != Some(INTERFACE_VERSION) {
        return Err(RuntimeError::Js(interface_refusal(js)));
    }
    Ok(())
}

/// Loaded after the bundle: whether the bundle took the raw host functions off `globalThis`
/// (`runtime-js/src/host.ts` captures and deletes `__host` as it loads) and registered the fetch
/// shim's call lookup (`runtime-js/src/approvals.ts`; the setter deletes itself). Nothing loaded
/// later, extensions included, can then reach the host except through the bundle's own modules,
/// or set the lookup.
const HOST_CHECK: (&str, &str) = (
    "pidroid-host-check",
    "export function gone() { return !(\"__host\" in globalThis) && !(\"__pidroidSetCallLookup\" in globalThis); }",
);
/// Test-hooks builds only: loaded before the bundle, it keeps the raw host table in a module
/// binding that [`Agent::debug_eval`] probes import as `__host`. Never a global after boot.
#[cfg(feature = "test-hooks")]
const DEBUG_HOST: (&str, &str) = (
    "pidroid-debug-host",
    "export const host = globalThis.__host;",
);
/// Longest wait for a discarded runtime's thread (and with it its host functions) to exit.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
/// Default [`AgentConfig::close_timeout`].
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest wait for a fresh runtime to load the bundle and boot the harness.
pub(crate) const BOOT_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest wait for one installed extension's load (its pin check and transpile, then its
/// modules and `install` call: fix wave M1). Its CPU is capped by the normal slice; this catches
/// a load that waits forever (a top-level `await` that never settles), which is treated like a
/// trip.
const EXT_LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Unattributed limit trips in a row (in runtimes with extensions loaded) after which runtimes
/// are built without installed extensions (fix round 1, ruling 1).
const MAX_UNATTRIBUTED_TRIPS: u32 = 2;
/// The `ExtensionFailed` reason of a version that tripped a limit while loading.
const TOO_MUCH_LOADING: &str = "it used too much time or memory while loading";
/// The `ExtensionFailed` reason of a version that tripped a limit after loading.
const TOO_MUCH_RUNNING: &str = "it used too much time or memory";
/// Reason of a version turned off by a failed re-test (spec §7.7), followed by `: <case>:
/// <error>` or `: <error>`.
const RETEST_FAILED: &str = "its tests failed after PiDroid was updated";
/// Load error (no notice) of an active version whose re-test could not run (fix wave M2),
/// followed by ` (<why>)`; cleared once a re-test passes.
const RETEST_UNAVAILABLE: &str = "its tests could not run yet; turn it off and on to retry";
/// [`RETEST_UNAVAILABLE`] of a version that lacks a package: turning it on downloads it.
const RETEST_LACKS_PACKAGES: &str =
    "a package it needs is not downloaded; turn it off and on while online to download it";
/// Longest error text an `ExtensionFailed` reason quotes (plan 2a "Notices added").
const EXT_ERROR_CHARS: usize = 300;
/// Default [`AgentConfig::storage_backoff`] (proposal).
const STORAGE_BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(16),
];

/// Stores `key` as built-in provider `provider_id`'s API key (the secret `provider-<id>`, bound
/// to the row's origin and header slots) in the data directory `data_dir`, sealed by `cipher`.
/// Takes the directory's lock, so it runs before [`Agent::start`] (or while no agent has
/// `data_dir` open) and fails with [`AgentError::DataDirLocked`] otherwise. An id that is not a
/// built-in row is [`AgentError::UnknownProvider`].
pub fn store_provider_key(
    data_dir: &Path,
    cipher: Arc<dyn SecretCipher>,
    provider_id: &str,
    key: &str,
) -> Result<(), AgentError> {
    let binding = builtin(provider_id)
        .and_then(builtin_binding)
        .ok_or_else(|| AgentError::UnknownProvider(provider_id.to_string()))?;
    let dir = Arc::new(DataDir::open(data_dir.to_path_buf())?);
    let policy = PolicyStore::in_data_dir(dir.clone())?;
    SecretStore::open(dir.secrets_file(), cipher, policy).set(binding, key)?;
    Ok(())
}

/// The [`Registry`] as it is now: `settings`' saved custom providers and the credentials
/// stored, as [`Registry::new`] counts them.
fn current_registry(settings: &Settings) -> Result<Registry, AgentError> {
    let customs = settings
        .customs
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    Ok(Registry::new(
        customs,
        current_ext_providers(&settings.extensions),
        settings.secrets.list()?,
    ))
}

/// [`Agent::secrets`]: the [`SecretStore`], with each change pushed to the running egress, its
/// model routes and the broker's provider list.
pub struct AgentSecrets<'a> {
    store: &'a SecretStore,
    live: &'a EgressSecrets,
    routes: &'a EgressRoutes,
    broker: &'a Broker,
    /// The saved custom providers the routes are built from ([`Agent::apply_providers`]).
    customs: &'a std::sync::RwLock<Vec<CustomProvider>>,
    /// The installed extensions, whose providers' routes are built from their versions.
    extensions: &'a ExtensionStore,
}

impl AgentSecrets<'_> {
    /// Every binding with its credential's state, by name. Never values.
    pub fn list(&self) -> Result<Vec<(SecretBinding, CredentialState)>, SecretError> {
        self.store.list()
    }

    /// [`SecretStore::secret_values`]: the values the bug report must not hold. Never log it.
    pub(crate) fn secret_values(&self) -> Result<Vec<(String, String)>, SecretError> {
        self.store.secret_values()
    }

    /// The one entry `name`: its binding and credential (tokens included: never log it).
    pub(crate) fn credential(
        &self,
        name: &str,
    ) -> Result<Option<(SecretBinding, Credential)>, SecretError> {
        self.store.credential(name)
    }

    /// [`SecretStore::set`], then refreshes egress.
    pub fn set(&self, binding: SecretBinding, value: &str) -> Result<(), SecretError> {
        let set = self.store.set(binding, value);
        set.and(self.refresh())
    }

    /// [`SecretStore::set_on_local_network`], then refreshes egress.
    pub fn set_on_local_network(
        &self,
        binding: SecretBinding,
        value: &str,
    ) -> Result<(), SecretError> {
        let set = self.store.set_on_local_network(binding, value);
        set.and(self.refresh())
    }

    /// [`SecretStore::put_credential`], then refreshes egress.
    pub fn put_credential(
        &self,
        binding: SecretBinding,
        credential: Credential,
    ) -> Result<(), SecretError> {
        let put = self.store.put_credential(binding, credential);
        put.and(self.refresh())
    }

    /// Test-only: secret `name`'s opened value (an API key's key), `None` when absent. Opening it
    /// proves the data key still unwraps (the update test, `mockSeedReadBack`).
    #[cfg(feature = "test-hooks")]
    pub fn debug_value(&self, name: &str) -> Result<Option<String>, SecretError> {
        Ok(self
            .store
            .bindings_with_values()?
            .into_iter()
            .find(|(b, _)| b.name == name)
            .map(|(_, v)| v))
    }

    /// [`SecretStore::remove`], then refreshes egress.
    pub fn remove(&self, name: &str) -> Result<(), SecretError> {
        let removed = self.store.remove(name);
        removed.and(self.refresh())
    }

    /// Reloads egress's secrets from the store, and the model routes and the broker's provider
    /// list from them and the saved custom providers (one [`Registry`], as [`Agent::start`]
    /// builds them), while egress's secrets are locked, so concurrent refreshes apply in order.
    /// On failure egress is left with no secrets, no routes and no providers (fail closed),
    /// cleared under the same lock.
    fn refresh(&self) -> Result<(), SecretError> {
        self.live.replace_with(|| {
            let fail_closed = || {
                self.routes.replace(Vec::new());
                self.broker.set_model_providers(Vec::new());
            };
            let read = match self.store.bindings_with_values() {
                Ok(read) => read,
                Err(e) => {
                    fail_closed();
                    return Err(e);
                }
            };
            let customs = self
                .customs
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            match self.store.list() {
                Ok(stored) => {
                    let reg =
                        Registry::new(customs, current_ext_providers(self.extensions), stored);
                    apply_registry(&reg, self.routes, self.broker);
                    Ok(reg.live_bindings(read))
                }
                Err(e) => {
                    fail_closed();
                    Err(e)
                }
            }
        })
    }
}

/// Replaces the model routes and the broker's provider list with `reg`'s (C16, Decision 3).
fn apply_registry(reg: &Registry, routes: &EgressRoutes, broker: &Broker) {
    routes.replace(reg.routes());
    broker.set_model_providers(reg.routed());
}

/// [`Agent::secrets`] of `settings`.
fn agent_secrets(settings: &Settings) -> AgentSecrets<'_> {
    AgentSecrets {
        store: &settings.secrets,
        live: &settings.egress_secrets,
        routes: &settings.model_routes,
        broker: &settings.broker,
        customs: &settings.customs,
        extensions: &settings.extensions,
    }
}

/// What the sign-in refresher's `on_change` reaches: the agent's settings, set once the agent
/// exists, held weakly so a refresh that outlives the agent (F3) changes nothing.
type AgentRef = Weak<Settings>;

/// The refresher's `on_change`: a renewed or expired sign-in was stored. Egress's secrets, the
/// model routes and the broker's provider list are reloaded at once, as
/// [`AgentSecrets::refresh`] does after any credential change. The runtime's provider list is
/// marked out of date, so it is sent again (an expired sign-in's provider and placeholder leave
/// it) before the runtime next admits input or chooses a model ([`Agent::sync_providers`]), not
/// in the middle of a run: Durable retries the refused request, and each retry is refused
/// `sign_in_expired` (or `sign_in_refresh_failed`) by egress, so the run ends with that reason
/// rather than `Provider is not configured`. A 401 from a model API never comes here (C15).
fn credentials_changed(
    agent: Arc<std::sync::OnceLock<AgentRef>>,
    core: tokio::runtime::Handle,
) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        let Some(settings) = agent.get().and_then(Weak::upgrade) else {
            return;
        };
        if let Err(e) = agent_secrets(&settings).refresh() {
            log::error!(target: "pidroid::agent", "reloading secrets after a sign-in renewal: {e}");
        }
        let settings = Arc::downgrade(&settings);
        core.spawn(async move {
            if let Some(settings) = settings.upgrade() {
                *settings.providers_stale.lock().await = true;
            }
        });
    })
}

#[derive(Clone)]
pub struct AgentConfig {
    /// The agent's data directory (see [`DataDir`]); locked while the agent runs.
    pub data_dir: PathBuf,
    /// What Rust knows of the configured MCP servers (plan 2e): an [`crate::app::App`] shares
    /// its own with every agent it starts. Each start sets its endpoints from
    /// `config/mcp.json` and points its read-only defaults at the agent's broker; egress
    /// checks every request to an endpoint against it.
    pub mcp: Arc<McpState>,
    /// The Anytype server's link (Anytype phase): an [`crate::app::App`] shares its own with
    /// every agent it starts. It must install into [`Self::mcp`] (built over the same
    /// `Arc<McpState>`). Each start configures it from `config/mcp.json`; each runtime boot
    /// attaches it (a no-op while attached, preflight F5); only [`Agent::close`] and dropping the
    /// agent detach it (unbind, drop the key). Default: a link with no bridge (desktop), which
    /// finds nothing installed.
    pub anytype: Arc<AnytypeLink>,
    /// Opens the sealed secrets in `keys/secrets.sealed`.
    pub cipher: Arc<dyn SecretCipher>,
    /// Test-only: `(real origin, loopback origin)` pairs; requests for the real origin really
    /// go to the loopback one, after every policy check. Needs the `test-hooks` feature;
    /// without it `start` fails with [`AgentError::OriginRewriteUnsupported`].
    pub origin_rewrites: Vec<(String, String)>,
    pub limits: RuntimeLimits,
    /// Base delay of the harness's retry backoff in ms. `None` keeps Durable's default; tests set
    /// a small value so retried 429/529 responses do not slow them down.
    pub retry_base_delay_ms: Option<u32>,
    /// Makes the agent's runtimes (one at start, one after each discard). Default: each in a
    /// `pidroid-runtime` child process beside the current executable ([`RemoteFactory`] over
    /// [`DesktopSpawner::beside_current_exe`], Part B, Phase 4 Task 12); Android sets its
    /// isolated `RuntimeService`. Tests may run them in process (`runtime::QuickJsFactory`, with
    /// `in-process-runtime`). A runtime that cannot start fails the start or restart, and nothing
    /// falls back to another factory.
    pub runtime_factory: Arc<dyn RuntimeFactory>,
    /// Wall time and the local day, shared by the broker and the model budget.
    pub clock: Arc<dyn Clock>,
    /// How long storage recovery waits before each of its attempts (default 1 s, 4 s, 16 s).
    pub storage_backoff: [Duration; 3],
    /// How long [`Agent::close`] waits for the harness to close before it stops the runtime
    /// anyway and returns [`AgentError::CloseTimeout`] (default 10 s).
    ///
    /// It bounds the harness close only: a restart in flight is waited for first, and the
    /// runtime and egress shutdowns that follow keep their own 10 s limits each, so a close can
    /// take longer (a restore kills the process anyway, owner ruling O12).
    pub close_timeout: Duration,
    /// The provider of `/shared` (the user's picked document trees); `None` (the default)
    /// leaves `/shared` out of the VFS.
    pub shared: Option<Arc<dyn SharedFs>>,
    /// Where untrusted content is converted ([`crate::convert`]: `web_fetch`'s HTML to text,
    /// `image_prepare`); default: a child process running `pidroid-convert` from next to the
    /// current executable ([`ChildRunner::beside_current_exe`]). Android passes its isolated
    /// service.
    pub converter: Arc<dyn Converter>,
    /// The package store, opened by the first agent start of this configuration and its clones: a process opens a
    /// store once.
    pub packages: Arc<std::sync::OnceLock<Arc<PackageStore>>>,
    /// The holds that keep the app awake for core work ([`crate::awake`]).
    pub awake: AwakeHolds,
    /// Where codemode scripts run ([`crate::codemode`]): each in a fresh child process; default
    /// a `pidroid-codemode` child from next to the current executable
    /// ([`ChildSpawner::beside_current_exe`]). Android passes its isolated `CodemodeService`.
    pub codemode_spawner: Arc<dyn CodemodeSpawner>,
    /// Where extensions' tests run ([`ExtTests`]): each sandbox job in a fresh child process;
    /// default a `pidroid-runtime` child from next to the current executable
    /// ([`ProcessSandbox`] over [`DesktopSpawner::beside_current_exe`]). Android passes its
    /// isolated runtime service (Task 7).
    pub sandbox: Arc<dyn SandboxRuntime>,
    /// The device sources of `pidroid:device` ([`crate::device`]): Android passes its
    /// `HostBridge`; `None` (the default) makes every `device_call` and `device_read` fail
    /// `unsupported`.
    pub device: Option<Arc<dyn Device>>,
    /// The device sources' rolling hour windows (P26): an [`crate::app::App`] shares its config's
    /// with every agent it starts, so stopping and starting the agent resets no window. Default:
    /// empty windows.
    pub rate_windows: Arc<RateWindows>,
    /// The conversation the runtime shows at boot (the UI's last selection); `None`, root's, or
    /// one that is not listed: the most recently updated listed conversation, or a new one when
    /// none is listed (never root, plan 2a Task 0).
    pub conversation: Option<String>,
    /// The app's cache directory, where surface media are staged (`<cache>/media/`,
    /// [`crate::media`]). Default: the process's temporary directory (1b points `TMPDIR` at
    /// the app cache on Android, which passes `cacheDir`; tests a temporary directory).
    pub cache_dir: PathBuf,
    /// Test-only: the media cache's cap in bytes instead of [`crate::media::CACHE_BYTES`].
    #[cfg(feature = "test-hooks")]
    pub debug_media_cache_bytes: Option<u64>,
    /// Test-only: the working directory of the conversations the runtime creates (default:
    /// each its own folder), the first one included on a fresh data directory.
    #[cfg(feature = "test-hooks")]
    pub debug_cwd: Option<String>,
    /// Test-only: VFS watches poll ([`WatchBackend::Polling`]) instead of using OS events.
    #[cfg(feature = "test-hooks")]
    pub debug_watch_polling: bool,
    /// Where the load of PiDroid's JavaScript is reported ([`crate::jsbuild::JsStatusHub`]); the
    /// app's UI watches the same one. Default: a hub of its own.
    pub js_status: crate::jsbuild::JsStatusHub,
    /// Where extension runs send their transient messages ([`crate::ui_runs::RunNotices`]); an
    /// [`crate::app::App`] shares its own with every agent it starts. Default: a hub of its own.
    pub run_notices: crate::ui_runs::RunNotices,
    /// The commands the runtime's extensions registered ([`crate::ui_runs::ExtCommands`]); an
    /// [`crate::app::App`] shares its own with every agent it starts. Default: a list of its own.
    pub ext_commands: crate::ui_runs::ExtCommands,
    /// Test-only: the converter and compiler of the JS load, instead of `converter` and the
    /// runtime factory's child. Lets many agents in one test process share one build of the base.
    #[cfg(feature = "test-hooks")]
    pub debug_js_pipeline: Option<(Arc<dyn Converter>, Arc<dyn crate::jsbuild::BundleCompiler>)>,
    /// Test-only: the UI feed's window holds `min` to `2 * min` entries (Durable's default:
    /// 50 to 100).
    #[cfg(feature = "test-hooks")]
    pub debug_ui_window_min: Option<u32>,
    /// Test-only: how often the runtime re-checks whether it waits only on the user while
    /// work is active, instead of `WAKE_RECHECK_MS` (15 s, `runtime-js/src/wake.ts`).
    #[cfg(feature = "test-hooks")]
    pub debug_wake_recheck_ms: Option<u32>,
    /// Test-only: the runtime also installs its debug tools (`debug_image`: a VFS image file
    /// as an unfitted image block, for the `fit-images` extension's test; `debug_count`: appends
    /// a line to `/workspace/debug-count.txt` and returns its line count, for codemode's tests).
    #[cfg(feature = "test-hooks")]
    pub debug_tools: bool,
    /// Test-only: the `mcp-http` built-in connects to no configured MCP server (`startMcp` is
    /// not called), so a test of egress alone sees only its own requests.
    #[cfg(feature = "test-hooks")]
    pub debug_mcp_off: bool,
    /// Test-only: codemode's interrupt budget instead of [`wire::CODEMODE_INTERRUPT_BUDGET`].
    /// The VM's fingerprint names it, so a script started under another budget cannot resume.
    #[cfg(feature = "test-hooks")]
    pub codemode_budget: Option<u64>,
    /// Test-only: host -> address pairs the egress's SSRF resolver answers instead of a real
    /// lookup ([`EgressConfig::dns_overrides`]), so a test can point a name at a private
    /// address.
    #[cfg(feature = "test-hooks")]
    pub debug_dns_overrides: Vec<(String, std::net::IpAddr)>,
    /// Test-only: how long a version may load before it is turned off, instead of
    /// [`EXT_LOAD_TIMEOUT`] (30 s).
    #[cfg(feature = "test-hooks")]
    pub debug_ext_load_timeout: Option<Duration>,
    /// Test-only: how long a runtime may take to load the bundle and boot the harness, instead of [`BOOT_TIMEOUT`] (60 s).
    #[cfg(feature = "test-hooks")]
    pub debug_boot_timeout: Option<Duration>,
    /// Test-only: the agent's [`ExtTests`] runs each wait at this gate once they hold the
    /// permit ([`ExtTests::debug_hold`]), from the start on.
    #[cfg(feature = "test-hooks")]
    pub debug_ext_tests_hold: Option<BootGate>,
    /// Test-only: the wall cap of the agent's [`ExtTests`] runs, instead of 30 s.
    #[cfg(feature = "test-hooks")]
    pub debug_ext_tests_wall: Option<Duration>,
    /// Test-only: unpack the bundled resources and the base without syncing every file to disk (the sync
    /// costs about a second per start). `false` by default, the shipped behavior, so the debug
    /// APK (built with `test-hooks`) still fsyncs on device; the desktop tests' helpers
    /// (`tests/common`) set it.
    #[cfg(feature = "test-hooks")]
    pub debug_skip_resources_sync: bool,
    /// Test-only: the start does not seed the source repository (the store and the working copy under
    /// `vfs/files/repos`: about 1,450 files that an export would carry and that a text search would find). `false`
    /// by default; the desktop tests' helpers (`tests/common`) set it. It sets a process-wide switch
    /// ([`crate::jsbuild::repo::debug_skip`]), so agents of one process share it.
    #[cfg(feature = "test-hooks")]
    pub debug_skip_source_repo: bool,
    /// Test-only: an image download's deadline instead of [`crate::media::IMAGE_FETCH_TIMEOUT`] (30 s).
    #[cfg(feature = "test-hooks")]
    pub debug_image_fetch_timeout: Option<Duration>,
    /// The sign-in HTTP client the refresher posts through ([`crate::signin::refresh`]): an
    /// [`crate::app::App`] hands its own (F3). `None`: the agent builds one at start.
    pub auth_http: Option<Arc<crate::egress::auth_http::AuthHttp>>,
    /// The runtime each sign-in refresh runs on, so it outlives the agent's egress (F3): an
    /// [`crate::app::App`] hands its core runtime's. `None`: the runtime [`Agent::start`] runs
    /// on.
    pub core_runtime: Option<tokio::runtime::Handle>,
    /// Test-only: the converter's deadline for a model image instead of
    /// [`crate::images::PREPARE_TIMEOUT`] (10 s).
    #[cfg(feature = "test-hooks")]
    pub debug_prepare_timeout: Option<Duration>,
    /// Test-only: the converter's deadline for HTML to text instead of
    /// [`crate::html_text::CONVERT_TIMEOUT`] (3 s).
    #[cfg(feature = "test-hooks")]
    pub debug_convert_timeout: Option<Duration>,
    /// Test-only: a codemode script's compute limit in ms instead of
    /// [`wire::CODEMODE_COMPUTE_MS`] (10 s).
    #[cfg(feature = "test-hooks")]
    pub debug_codemode_compute_ms: Option<u64>,
    /// Where free space is read from.
    pub disk: crate::disk_space::DiskSpace,
}

impl AgentConfig {
    /// A config with the defaults: no origin rewrite, default limits, Durable's retry backoff
    /// and runtimes in child processes.
    pub fn new(data_dir: PathBuf, cipher: Arc<dyn SecretCipher>) -> Self {
        let mcp: Arc<McpState> = Arc::default();
        Self {
            data_dir,
            anytype: AnytypeLink::new(None, mcp.clone(), trusted_certs(None)),
            mcp,
            cipher,
            origin_rewrites: Vec::new(),
            limits: RuntimeLimits::default(),
            retry_base_delay_ms: None,
            runtime_factory: Arc::new(RemoteFactory::new(Arc::new(
                DesktopSpawner::beside_current_exe(),
            ))),
            clock: Arc::new(SystemClock),
            storage_backoff: STORAGE_BACKOFF,
            close_timeout: CLOSE_TIMEOUT,
            shared: None,
            converter: Arc::new(ChildRunner::beside_current_exe()),
            packages: Arc::default(),
            awake: AwakeHolds::default(),
            codemode_spawner: Arc::new(ChildSpawner::beside_current_exe()),
            sandbox: Arc::new(ProcessSandbox::new(Arc::new(
                DesktopSpawner::beside_current_exe(),
            ))),
            device: None,
            rate_windows: Arc::default(),
            conversation: None,
            cache_dir: std::env::temp_dir(),
            auth_http: None,
            core_runtime: None,
            #[cfg(feature = "test-hooks")]
            debug_media_cache_bytes: None,
            #[cfg(feature = "test-hooks")]
            debug_cwd: None,
            #[cfg(feature = "test-hooks")]
            debug_watch_polling: false,
            js_status: Default::default(),
            run_notices: Default::default(),
            ext_commands: Default::default(),
            #[cfg(feature = "test-hooks")]
            debug_js_pipeline: None,
            #[cfg(feature = "test-hooks")]
            debug_ui_window_min: None,
            #[cfg(feature = "test-hooks")]
            debug_wake_recheck_ms: None,
            #[cfg(feature = "test-hooks")]
            debug_tools: false,
            #[cfg(feature = "test-hooks")]
            debug_mcp_off: false,
            #[cfg(feature = "test-hooks")]
            codemode_budget: None,
            #[cfg(feature = "test-hooks")]
            debug_dns_overrides: Vec::new(),
            #[cfg(feature = "test-hooks")]
            debug_ext_load_timeout: None,
            #[cfg(feature = "test-hooks")]
            debug_boot_timeout: None,
            #[cfg(feature = "test-hooks")]
            debug_ext_tests_hold: None,
            #[cfg(feature = "test-hooks")]
            debug_ext_tests_wall: None,
            #[cfg(feature = "test-hooks")]
            debug_skip_resources_sync: false,
            #[cfg(feature = "test-hooks")]
            debug_skip_source_repo: false,
            #[cfg(feature = "test-hooks")]
            debug_image_fetch_timeout: None,
            #[cfg(feature = "test-hooks")]
            debug_prepare_timeout: None,
            #[cfg(feature = "test-hooks")]
            debug_convert_timeout: None,
            #[cfg(feature = "test-hooks")]
            debug_codemode_compute_ms: None,
            disk: Default::default(),
        }
    }
}

/// How [`Agent::submit`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitOutcome {
    /// The submission settled with an answer.
    Answered,
    /// The turn is parked: nothing can run until a signal arrives (an approval answer) or a
    /// sleep more than 2 minutes away comes due. Answer it, then [`Agent::resume`].
    Parked,
    /// A surface's message became no turn ([`Agent::submit_ui_message`]).
    Dropped,
    /// Taken out of the queue (Stop, Take back) before it reached the transcript
    /// ([`Agent::submit_input`] only).
    Withdrawn,
    /// Stored, then the runtime ended before the outcome was known (a composer send only).
    Interrupted,
}

/// Told once a submission is admitted: stored, whatever becomes of its run.
pub type Admitted<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>>;

/// What the harness needs next ([`Agent::resume`]): `active` while work can run, `at_ms` the
/// earliest sleep (epoch ms), if any.
///
/// While every live task waits only on the user (plan 2c Task 7, owner answer 2: an approval
/// card, a call parked at its gate, a script awaiting such calls), the runtime reports it
/// inactive (`runtime-js/src/wake.ts` `reportedWake`) with `waiting_on_user` set, so the plan
/// lets the process stop. `suspendable` adds that no replay-unsafe call is running, so `App`
/// may close the agent cleanly ([`crate::app`] "Waiting on the user").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WakeState {
    pub active: bool,
    pub at_ms: Option<u64>,
    /// The earliest sleep of a must-fire task (a schedule), epoch ms: the one alarm the awake
    /// cap's pause keeps ([`crate::waker::capped`]).
    pub alarm_at_ms: Option<u64>,
    pub waiting_on_user: bool,
    pub suspendable: bool,
}

impl WakeState {
    /// Nothing runs and no sleep is due: the value before any report.
    pub const IDLE: Self = Self {
        active: false,
        at_ms: None,
        alarm_at_ms: None,
        waiting_on_user: false,
        suspendable: false,
    };

    /// From the runtime's `{active, at, alarmAt?, waitingOnUser?, suspendable?}` (`at` and
    /// `alarmAt`: epoch ms, or `null` or absent for `alarmAt`; the flags default to `false`, and `suspendable` needs
    /// `waitingOnUser`).
    fn from_js(v: &Value) -> Option<Self> {
        let ms = |at: &Value| Some(at.as_f64().filter(|at| at.is_finite())?.max(0.0) as u64);
        let at_ms = match &v["at"] {
            Value::Null => None,
            at => Some(ms(at)?),
        };
        let alarm_at_ms = match &v["alarmAt"] {
            Value::Null => None,
            at => Some(ms(at)?),
        };
        let flag = |k: &str| match &v[k] {
            Value::Null => Some(false),
            f => f.as_bool(),
        };
        let waiting_on_user = flag("waitingOnUser")?;
        Some(Self {
            active: v["active"].as_bool()?,
            at_ms,
            alarm_at_ms,
            waiting_on_user,
            suspendable: waiting_on_user && flag("suspendable")?,
        })
    }
}

/// The user's text for a send the runtime refused because it would wait behind a reply past the
/// limits (`runtime-js/src/composer-sends.ts`); `None` for any other error.
fn waiting_refusal(message: &str) -> Option<&'static str> {
    let m = message.strip_prefix("Error: ").unwrap_or(message);
    let m = m.strip_prefix("LimitExceeded: ")?;
    if m.starts_with("20 messages are already waiting") {
        Some("20 messages are already waiting. Take one back, or send this after the reply.")
    } else if m.starts_with("that message is too long to wait") {
        Some("That message is too long to wait behind a reply. Send it after the reply.")
    } else {
        None
    }
}

#[cfg(test)]
mod waiting_refusal_tests {
    use super::waiting_refusal;

    #[test]
    fn the_runtimes_waiting_limits_have_the_users_words() {
        let count = waiting_refusal("Error: LimitExceeded: 20 messages are already waiting");
        assert!(count.is_some_and(|t| t.starts_with("20 messages")));
        let long =
            waiting_refusal("LimitExceeded: that message is too long to wait behind a reply");
        assert!(long.is_some_and(|t| t.starts_with("That message is too long")));
        assert_eq!(waiting_refusal("LimitExceeded: something else"), None);
        assert_eq!(waiting_refusal("boom"), None);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// A send is past the limits on waiting or unadmitted messages; the text is the user's.
    #[error("{0}")]
    CannotWait(&'static str),
    /// Not a built-in provider's id.
    #[error("unknown provider {0}")]
    UnknownProvider(String),
    #[error(transparent)]
    Secret(#[from] SecretError),
    /// The backup before a Pi Durable upgrade failed or was refused ([`crate::backup`]): too
    /// little space, or data from a newer version. The agent does not start; the text is the
    /// user's.
    #[error(transparent)]
    Backup(#[from] crate::backup::BackupError),
    /// An origin rewrite was asked for, but this build lacks the `test-hooks` feature, so the
    /// request would silently go to the real origin instead.
    #[error("origin rewrites need a build with the test-hooks feature")]
    OriginRewriteUnsupported,
    /// The origin rewrite target is not loopback (`127.0.0.1`, `::1` or `localhost`); the
    /// real key would be sent there.
    #[error("origin rewrite target must be loopback (127.0.0.1, ::1 or localhost): {0}")]
    OriginRewriteNotLoopback(String),
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
    /// The runtime was discarded and a fresh one booted while this call was in flight.
    /// Interrupted work is recovered; call [`Agent::resume`] to finish it.
    #[error("the runtime was restarted while this call was in flight")]
    RuntimeRestarted,
    /// A discarded runtime could not be replaced; the next call tries again.
    #[error("runtime restart failed: {0}")]
    RestartFailed(String),
    #[error("unexpected result from the runtime: {0}")]
    BadResult(String),
    /// Another agent (in this process or another) has the data directory open.
    #[error("data directory is locked")]
    DataDirLocked,
    #[error("io: {0}")]
    Io(String),
    /// The no-fallback checks Rust runs refuse the model (spec "No silent fallback", checks
    /// 0–2): `default` when a new conversation would start from the stored default, else the
    /// conversation's. [`crate::app::AppError::ModelUnavailable`] for the UI.
    #[error("ModelUnavailable ({reason:?}): {model_id}")]
    ModelUnavailable {
        model_id: String,
        default: bool,
        reason: UnavailableReason,
    },
    /// PiDroid's JavaScript could not be loaded (built, compiled or cached; or its data is from
    /// an incompatible build). The text is the user's. The app stays up in its `Failed` state and
    /// [`crate::ui::api::js_build_status`] reports the same; `retryable` says whether trying
    /// again can help ([`crate::app::App::retry_js_build`]).
    #[error("{message}")]
    JsBuild { message: String, retryable: bool },
    /// The start failed while storage was low ([`crate::disk_space`]); what failed is in the log.
    #[error("Your phone's storage is full. Free up some space, then try again.")]
    StorageFull,
    /// `policy.db` could not be opened.
    #[error(transparent)]
    Policy(#[from] PolicyError),
    /// [`Agent::close`]: the harness did not close in time.
    #[error("close timed out: {0}")]
    CloseTimeout(String),
    /// Storage could not be recovered ([`AgentState::Terminal`]); start a new agent.
    #[error("storage is unrecoverable: {0}")]
    Terminal(String),
    /// `surfaces.db` could not be opened (another version, say).
    #[error(transparent)]
    Surface(#[from] SurfaceError),
    /// The extension store could not be opened.
    #[error(transparent)]
    Extension(#[from] ExtError),
    /// The skills' review record (`config/skills.json`) could not be opened (another version,
    /// say: clear PiDroid's storage).
    #[error(transparent)]
    Skills(#[from] crate::skills::SkillsError),
    /// `config/mcp.json` could not be read (another version, say).
    #[error(transparent)]
    Mcp(#[from] crate::mcp::McpError),
    /// `config/providers.json` could not be read (another version, say).
    #[error(transparent)]
    Providers(#[from] crate::providers::custom::ProvidersError),
    /// A submission's prompt template was refused (plan 2f Task 2): a name that is no template
    /// name, one the runtime did not find, or an expansion over 256 KiB.
    #[error(transparent)]
    Templates(#[from] crate::templates::TemplatesError),
}

impl From<DataDirError> for AgentError {
    fn from(e: DataDirError) -> Self {
        match e {
            DataDirError::Locked => Self::DataDirLocked,
            DataDirError::Io(e) => Self::Io(e),
        }
    }
}

/// What [`Agent`] needs to build its parts again.
struct Settings {
    /// The trusted policy store; the audit sink of every runtime's storage and egress. It holds
    /// the data directory too, so the lock outlives every handle on it (a [`GrantAdmin`],
    /// [`ApprovalChannel`] or [`ModelBudget`] kept after [`Agent::close`]).
    policy: Arc<PolicyStore>,
    /// The report ring and storage state; told each commit of every runtime's storage.
    diag: Arc<Diag>,
    /// The capability broker over `policy`; shared by every runtime's host functions.
    broker: Arc<Broker>,
    /// The MCP endpoints and observed tools, shared with every egress this agent builds.
    mcp: Arc<McpState>,
    /// The Anytype server's link, attached at the first boot and detached at close or drop.
    anytype: Arc<AnytypeLink>,
    /// What the link tells this agent ([`AgentAnytypeHook`]).
    anytype_hook: Arc<AgentAnytypeHook>,
    /// The model budget over `policy`; shared by every runtime's egress.
    budget: Arc<ModelBudget>,
    /// The sealed secrets in `policy`, shared with the sign-in refresher (its one write lock).
    secrets: Arc<SecretStore>,
    /// Gives egress each sign-in's access token, renewed before it expires (C5);
    /// [`Agent::close`] waits for its refreshes in flight.
    tokens: Arc<Refresher>,
    /// Home's pinned surfaces (`db/surfaces.db`), the store's one read-write connection.
    /// Declared before `data_dir`, so it closes before the lock is released. Shared with the
    /// `surface_update` host function of every runtime.
    surfaces: Arc<SurfaceStore>,
    /// Wall time, for the surfaces' `updated_ms`.
    clock: Arc<dyn Clock>,
    /// What every runtime's egress substitutes; refreshed from `secrets` on every change made
    /// through [`Agent::secrets`].
    egress_secrets: EgressSecrets,
    /// The model routes every runtime's egress applies.
    model_routes: EgressRoutes,
    /// The saved custom providers the routes and the broker's list are built from; replaced by
    /// [`Agent::apply_providers`].
    customs: Arc<std::sync::RwLock<Vec<CustomProvider>>>,
    /// Held while the runtime is sent its provider list ([`Agent::apply_providers`],
    /// [`Agent::sync_providers`]), so the list read last is the one sent last. `true` while the
    /// runtime's list is out of date: its last `setProviders` failed.
    providers_stale: tokio::sync::Mutex<bool>,
    /// Set when the active extension set changed where no runtime call could be awaited
    /// ([`turn_off`]): the runtime's list is sent again before its next use, as after a failed
    /// `setProviders`.
    providers_dirty: std::sync::atomic::AtomicBool,
    /// The open data directory. Each [`SqliteHost`], [`Vfs`] and the [`PolicyStore`] hold a
    /// clone too, so its lock outlives the agent until the last of them is gone.
    data_dir: Arc<DataDir>,
    origin_rewrites: Vec<(String, String)>,
    limits: RuntimeLimits,
    retry_base_delay_ms: Option<u32>,
    runtime_factory: Arc<dyn RuntimeFactory>,
    storage_backoff: [Duration; 3],
    close_timeout: Duration,
    /// The latest wake the runtime reported (`wake_changed`) or [`Agent::resume`] returned.
    /// A hint from the untrusted runtime: it only steers scheduling.
    wake: Arc<watch::Sender<WakeState>>,
    /// Set while `App`'s awake cap pauses the work ([`Agent::set_scheduling_paused`]); every
    /// runtime boots with it, so a restarted runtime stays paused.
    scheduling_paused: std::sync::atomic::AtomicBool,
    /// Test-only: each boot waits for this gate after reading `scheduling_paused`
    /// ([`Agent::debug_hold_boot`]).
    #[cfg(feature = "test-hooks")]
    debug_hold_boot: std::sync::Mutex<Option<BootGate>>,
    /// Test-only: the next [`Agent::set_scheduling_paused`] stores the flag, then fails with
    /// [`AgentError::RuntimeRestarted`] without reaching the runtime.
    #[cfg(feature = "test-hooks")]
    debug_lose_set_paused: std::sync::atomic::AtomicBool,
    /// The latest `ui_conversation` push, parsed and capped ([`Agent::ui_window`]). From the
    /// untrusted runtime: it only feeds the conversation view.
    ui_window: Arc<watch::Sender<Option<Arc<UiPush>>>>,
    /// The UI feed's window minimum; `None` keeps Durable's default.
    ui_window_min: Option<u32>,
    /// The runtime's waiting re-check period; `None` keeps its default (test-only).
    wake_recheck_ms: Option<u32>,
    /// Test-only ([`AgentConfig::debug_tools`]): the runtime installs its debug tools.
    debug_tools: bool,
    /// Test-only ([`AgentConfig::debug_mcp_off`]): the runtime connects to no MCP server.
    debug_mcp_off: bool,
    /// The latest `ui_conversations` push (the conversation list), parsed, cleaned and sorted
    /// ([`Agent::watch_conversations`]). From the untrusted runtime: display data only.
    conversations: Arc<watch::Sender<Option<Arc<Vec<UiConversationMeta>>>>>,
    /// The conversation the runtime shows: the one each boot reported, then each
    /// [`Agent::select_conversation`]; a restarted runtime boots showing it.
    selected: std::sync::Mutex<Option<String>>,
    /// Conversations whose Stop discards the runtime ([`Agent::stop_turn`]), each with the
    /// generation discarded: the runtime that replaces that generation, whoever restarts it,
    /// aborts their work before anything else calls it ([`rebuild`]), so the run the discarded
    /// child never aborted is not resumed. [`rebuild`] drops entries of any other generation,
    /// so none outlives its restart.
    stopped: std::sync::Mutex<Vec<(u64, String)>>,
    /// The working directory of new conversations; `None` keeps the runtime's default.
    cwd: Option<String>,
    watch_backend: WatchBackend,
    /// PiDroid's JavaScript as bytecode ([`crate::jsbuild::load_effective`]), loaded at start and
    /// again for each switch to another generation ([`AgentHost::restart_onto_active`]); every runtime
    /// loads what it holds when it boots.
    js_code: std::sync::RwLock<Arc<BundleCode>>,
    /// The key of the JavaScript build [`Settings::js_code`] holds ([`load_js`]'s): it changes with
    /// every change to PiDroid's own code, a new generation built on the device included, so a
    /// built-in extension's runs record it as their version ([`current_run_version`]).
    js_build: std::sync::RwLock<String>,
    /// What [`load_js`] needs, kept for the loads that follow an install or a rollback.
    js_inputs: JsInputs,
    /// Held across a whole install or rollback ([`crate::jsbuild::InstallEnv::lock`]).
    switch_lock: Arc<tokio::sync::Mutex<()>>,
    /// Set (for good) by [`Agent::close`] and drop: a switch waiting for idle ends instead of restarting a runtime on a
    /// closed agent, and so lets go of the data directory.
    closing: tokio::sync::watch::Sender<bool>,
    /// Test-only: the per-file fsync of `/resources` and the base is skipped ([`AgentConfig::debug_skip_resources_sync`]).
    skip_resources_sync: bool,
    /// Where free space is read from ([`AgentConfig::disk`]).
    disk: crate::disk_space::DiskSpace,
    /// Test-only: the egress's DNS overrides.
    #[cfg(feature = "test-hooks")]
    dns_overrides: Vec<(String, std::net::IpAddr)>,
    /// How long a version may load ([`EXT_LOAD_TIMEOUT`]; tests shorten it).
    ext_load_timeout: Duration,
    /// How long a runtime may take to load the bundle and boot the harness ([`BOOT_TIMEOUT`]; tests shorten it).
    boot_timeout: Duration,
    /// Whether the latest [`boot_parts`] got as far as handing the runtime the bundle's code (the boot watchdog counts a
    /// failed start only then).
    code_started: std::sync::atomic::AtomicBool,
    /// The last boot failed because the runtime refused the bytecode itself (loading it), not because it could not start
    /// ([`Agent::start`]'s drop of a cached base build keys on this).
    code_refused: std::sync::atomic::AtomicBool,
    shared: Option<Arc<dyn SharedFs>>,
    /// Held by core work that keeps the foreground service up ([`crate::waker`]).
    awake: AwakeHolds,
    /// The converter of every runtime's `html_text` and `image_prepare`.
    converter: Arc<dyn Converter>,
    /// Starts the codemode children of every runtime's `codemode_*` host functions.
    codemode_spawner: Arc<dyn CodemodeSpawner>,
    /// The codemode VMs' caps: the defaults, or a test's interrupt budget.
    codemode_limits: wire::VmLimits,
    /// A codemode script's compute limit in ms ([`wire::CODEMODE_COMPUTE_MS`]).
    codemode_compute_ms: u64,
    /// The converter's deadline for a model image ([`crate::images::PREPARE_TIMEOUT`]).
    prepare_timeout: Duration,
    /// The converter's deadline for HTML to text ([`crate::html_text::CONVERT_TIMEOUT`]).
    convert_timeout: Duration,
    /// The platform's device sources, for every runtime's `device_call` and `device_read`.
    device: Option<Arc<dyn Device>>,
    /// The device sources' rate windows, kept across runtime and agent restarts (P26).
    rate_windows: Arc<RateWindows>,
    /// Where extension runs' transient messages go (`ui_run_notice`).
    run_notices: crate::ui_runs::RunNotices,
    /// The extensions' commands, as the current runtime reports them (`ui_commands`).
    ext_commands: crate::ui_runs::ExtCommands,
    /// Surface media staging ([`crate::media`]): its cache, cap and slots.
    media: crate::media::MediaCache,
    /// The installed extensions: the data directory's one store (its start-up sweep ran when
    /// the agent opened it).
    extensions: Arc<ExtensionStore>,
    /// The skills' review record and Settings view ([`crate::skills`]).
    skills: Arc<crate::skills::Skills>,
    /// Installed extensions' files as JS (`cache/ext-js`), transpiled by `converter`.
    transpile: Arc<TranspileCache>,
    /// Runs extensions' tests in the sandbox, over `transpile`.
    tests: Arc<ExtTests>,
    /// What installed extensions with packages are built with ([`crate::ext::bundle`]).
    builds: BuildDeps,
    /// The source change the agent last proposed ([`crate::jsbuild::proposal`]), snapshotted.
    source_proposals: Arc<crate::jsbuild::SourceProposals>,
    /// Builds and smoke tests a proposed source change.
    candidate_env: Arc<crate::jsbuild::CandidateEnv>,
    /// The extension names `pidroid:*` host functions accept: the built-ins and those the
    /// current runtime loaded.
    known: KnownExtensions,
    /// Which extension owns each tool of the current runtime, for attributing a lease.
    ext_tools: ExtTools,
    /// Why the extension store's start-up sweep failed, if it did: then no extension loads.
    extensions_unreadable: Option<String>,
    /// Whether the notice saying extensions were not loaded (unreadable, or skipped after
    /// unattributed trips) was added already.
    extensions_skipped_noticed: std::sync::atomic::AtomicBool,
    /// The versions this agent turned off, skipped by every later load even if turning them
    /// off in the store failed.
    turned_off: std::sync::Mutex<std::collections::BTreeSet<(String, String)>>,
    /// Serializes [`Agent::activate`], [`Agent::deactivate`] and [`Agent::delete_extension`].
    activation: tokio::sync::Mutex<()>,
    /// `<name>@<version>` while [`Agent::activate`] loads that (inactive) version: a limit trip
    /// it causes is blamed on it ([`note_trip`]), and the active version stays.
    activating: std::sync::Mutex<Option<String>>,
    /// Limit trips in a row that named no extension, in runtimes that had extensions loaded,
    /// with no successful call in between ([`note_trip`]).
    unattributed_trips: std::sync::atomic::AtomicU32,
    /// Set after [`MAX_UNATTRIBUTED_TRIPS`] of them: runtimes are built without installed
    /// extensions until the agent is started again (the store is unchanged).
    skip_extensions: std::sync::atomic::AtomicBool,
    /// The generation of the parts in place, sent after each restart, so [`watch_deaths`]
    /// moves on to the new runtime.
    generations: watch::Sender<u64>,
    /// Test-only: how many runtimes this agent booted ([`Agent::debug_boots`]).
    #[cfg(feature = "test-hooks")]
    boots: std::sync::atomic::AtomicU32,
}

/// One runtime and the host services it uses.
struct Parts {
    rt: Arc<dyn AgentRuntime>,
    /// The host functions `rt` was spawned with (emptied by [`close_parts`], since they own
    /// `sqlite` and `egress`).
    host: HostTable,
    /// `None` once closed by a restart that then failed.
    sqlite: Option<Arc<SqliteHost>>,
    egress: Option<Arc<Egress>>,
    /// The VFS whose readers [`close_parts`] closes.
    vfs: Arc<Vfs>,
    /// The broker whose waiting host calls [`close_parts`] releases.
    broker: Arc<Broker>,
    /// The runtime's module source: the bundle's chunks and the installed extensions it loaded.
    modules: Arc<AgentChunks<ExtModules>>,
    /// Bumped by every restart, so concurrent failures restart only once.
    generation: u64,
    /// How long the restart that built these parts took (from poison to booted).
    restart_took: Option<Duration>,
    /// Whether this runtime's limit hit is in [`crate::limit_log`]: a restart that fails is
    /// retried on the same runtime.
    limit_recorded: std::sync::atomic::AtomicBool,
}

/// Test-only: [`Agent::debug_hold_boot`]'s pair of gates.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Default)]
pub struct BootGate {
    pub reached: Arc<tokio::sync::Notify>,
    pub release: Arc<tokio::sync::Notify>,
}

/// A booted harness with its conversations on the provider's model (Durable's root is hidden:
/// never listed, selected or submitted to).
pub struct Agent {
    settings: Arc<Settings>,
    /// In an `Arc` so a restart task can own the write guard (see [`restart`]).
    parts: Arc<RwLock<Parts>>,
    /// The storage recovery task (see [`recover`]), aborted when the agent closes or drops.
    recovery: tokio::task::JoinHandle<()>,
    /// The re-test pass (see [`retest_pass`]), aborted when the agent closes or drops.
    retests: tokio::task::JoinHandle<()>,
    /// Tells the runtime which tasks wait on a card ([`push_waiting`]), aborted when the agent
    /// closes or drops.
    waiting: tokio::task::JoinHandle<()>,
    /// Restarts a runtime that died while nothing called it ([`watch_deaths`]), aborted when
    /// the agent closes or drops.
    deaths: tokio::task::JoinHandle<()>,
    /// Installs the source change the user approved ([`install_when_approved`]), aborted when the
    /// agent closes or drops.
    installer: tokio::task::JoinHandle<()>,
    /// The turns running now (`submit`, `submitUiMessage`, `retryConversation` calls in flight),
    /// by conversation id (`""`: the one shown), for [`Agent::stop_turn`].
    turns: Arc<watch::Sender<std::collections::HashMap<String, usize>>>,
    /// Closed once the re-test pass ended.
    retests_done: watch::Receiver<()>,
    /// Test-only: [`Agent::debug_hold_resume`]'s gate.
    #[cfg(feature = "test-hooks")]
    hold_resume: std::sync::Mutex<Option<Arc<tokio::sync::Notify>>>,
    /// Test-only: [`Agent::debug_delay_stop_restart`]'s delay.
    #[cfg(feature = "test-hooks")]
    stop_restart_delay: std::sync::Mutex<Option<Duration>>,
}

/// How long [`Agent::stop_turn`] waits for a stopped turn to end before it discards the
/// runtime (Phase 4b carry a).
pub const STOP_GRACE: Duration = Duration::from_secs(10);

/// How [`Agent::stop_turn`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    /// The turn ended (or none was running) within [`STOP_GRACE`].
    Stopped,
    /// It had not: the runtime was discarded, and the turn failed with it.
    Discarded,
}

/// One running turn of a conversation ([`Agent::turn`]).
struct TurnGuard<'a> {
    agent: &'a Agent,
    key: String,
}

impl Drop for TurnGuard<'_> {
    fn drop(&mut self) {
        self.agent.turns.send_modify(|t| {
            if let Some(n) = t.get_mut(&self.key) {
                *n -= 1;
                if *n == 0 {
                    t.remove(&self.key);
                }
            }
        });
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.recovery.abort();
        self.retests.abort();
        self.waiting.abort();
        self.deaths.abort();
        self.installer.abort();
        self.settings.closing.send_replace(true);
        // Settings no longer shows this agent's MCP connections.
        self.settings.mcp.detach_broker(&self.settings.broker);
        // The runtime stops with the agent: unbind Anytype and drop its key (a no-op after
        // `close` detached it).
        self.settings.anytype.detach();
    }
}

/// What the Anytype link tells a running agent ([`AnytypeHook`]): an endpoint change reaches
/// the runtime as `mcpChanged`; a revoke files one `AnytypeApprovalNeeded` notice, which `Ready`
/// dismisses. Holds the agent only weakly; each call runs in its own task.
struct AgentAnytypeHook {
    parts: std::sync::OnceLock<Weak<RwLock<Parts>>>,
    rt: tokio::runtime::Handle,
    /// The notice changes, applied in order by one task ([`AgentAnytypeHook::new`]), so a
    /// dismiss never overtakes the add before it and two quick revokes file one notice.
    notices: tokio::sync::mpsc::UnboundedSender<(String, bool)>,
    /// Test-only: how many `mcpChanged` the hook sent ([`Agent::debug_anytype_nudges`]).
    #[cfg(feature = "test-hooks")]
    nudges: std::sync::atomic::AtomicU32,
}

impl AgentAnytypeHook {
    /// A hook over `policy`; its notice task ends when the hook is dropped.
    fn new(policy: Weak<PolicyStore>) -> Self {
        let rt = tokio::runtime::Handle::current();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, bool)>();
        rt.spawn(async move {
            while let Some((server, revoked)) = rx.recv().await {
                let Some(policy) = policy.upgrade() else {
                    return;
                };
                let _ = tokio::task::spawn_blocking(move || {
                    Self::apply_notice(&policy, &server, revoked)
                })
                .await;
            }
        });
        Self {
            parts: std::sync::OnceLock::new(),
            rt,
            notices: tx,
            #[cfg(feature = "test-hooks")]
            nudges: std::sync::atomic::AtomicU32::new(0),
        }
    }

    /// Files (`revoked`, unless one is open) or dismisses server `server`'s
    /// `AnytypeApprovalNeeded` notice.
    fn notice(&self, server: &str, revoked: bool) {
        let _ = self.notices.send((server.to_owned(), revoked));
    }

    fn apply_notice(policy: &PolicyStore, server: &str, revoked: bool) {
        {
            let res = policy.notices().and_then(|open| {
                let open: Vec<i64> = open
                    .into_iter()
                    .filter(|n| {
                        n.kind == NoticeKind::AnytypeApprovalNeeded && n.detail["server"] == *server
                    })
                    .map(|n| n.id)
                    .collect();
                if revoked {
                    if open.is_empty() {
                        policy.add_notice(
                            NoticeKind::AnytypeApprovalNeeded,
                            json!({ "server": server }),
                        )?;
                    }
                } else {
                    for id in open {
                        policy.dismiss_notice(id)?;
                    }
                }
                Ok(())
            });
            if let Err(e) = res {
                log::warn!(target: "pidroid::agent", "the Anytype approval notice: {e}");
            }
        }
    }
}

impl AgentAnytypeHook {
    /// Tells the running runtime that `mcp_config` changed (`mcpChanged`), in its own task;
    /// nothing while the agent is still booting (it tells the runtime once it is up). Also
    /// [`McpState::set_nudge`]'s hook: a server that needs a sign-in leaves the runtime at once.
    /// Returns whether it was sent.
    fn mcp_changed(&self, why: &'static str) -> bool {
        let Some(parts) = self.parts.get().cloned() else {
            return false;
        };
        self.rt.spawn(async move {
            let Some(parts) = parts.upgrade() else { return };
            let rt = parts.read().await.rt.clone();
            drop(parts);
            if let Err(e) = rt.call(MODULE, "mcpChanged", Message::json("[]")).await {
                log::warn!(target: "pidroid::agent", "telling the runtime {why}: {e}");
            }
        });
        true
    }
}

impl AnytypeHook for AgentAnytypeHook {
    fn endpoint_changed(&self) {
        // Still booting: the agent tells the runtime once it is up (`Agent::start`).
        if !self.mcp_changed("Anytype changed") {
            return;
        }
        #[cfg(feature = "test-hooks")]
        self.nudges
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn ready(&self, server: &str) {
        self.notice(server, false);
    }

    fn approval_revoked(&self, server: &str) {
        self.notice(server, true);
    }
}

/// What [`load_js`] takes from the [`AgentConfig`] (cloned before the config is taken apart).
#[derive(Clone)]
struct JsInputs {
    status: crate::jsbuild::JsStatusHub,
    converter: Arc<dyn Converter>,
    factory: Arc<dyn RuntimeFactory>,
    limits: RuntimeLimits,
    #[cfg(feature = "test-hooks")]
    pipeline: Option<(Arc<dyn Converter>, Arc<dyn crate::jsbuild::BundleCompiler>)>,
}

impl JsInputs {
    /// The converter and bundle compiler of the pipeline: the same two the boot build uses, so a candidate is built as the
    /// running source is (tests may replace both).
    fn pipeline(&self) -> (Arc<dyn Converter>, Arc<dyn crate::jsbuild::BundleCompiler>) {
        let child_compiler: Arc<dyn crate::jsbuild::BundleCompiler> =
            Arc::new(crate::jsbuild::RuntimeCompiler {
                factory: self.factory.clone(),
                limits: self.limits,
            });
        #[cfg(feature = "test-hooks")]
        if let Some(p) = self.pipeline.clone() {
            return p;
        }
        (self.converter.clone(), child_compiler)
    }

    fn of(cfg: &AgentConfig) -> Self {
        Self {
            status: cfg.js_status.clone(),
            converter: cfg.converter.clone(),
            factory: cfg.runtime_factory.clone(),
            limits: cfg.limits,
            #[cfg(feature = "test-hooks")]
            pipeline: cfg.debug_js_pipeline.clone(),
        }
    }
}

/// The overlay start [`watchdog_begin`] counted, until it is known to have been the code's: dropping it takes the count
/// back ([`crate::jsbuild::BootWatchdog::forgive`]), [`Self::keep`] and [`Self::booted`] settle it.
struct CountedStart {
    root: std::path::PathBuf,
    id: Option<u64>,
    /// Whether this start is in the watchdog's count. One made with storage low is not, so there is nothing to take back.
    recorded: bool,
    disk: crate::disk_space::DiskSpace,
}

impl CountedStart {
    /// The count stands: the code ran and failed. With storage low the failure may not be the code's, so the count
    /// is taken back after all.
    fn keep(&mut self) {
        if !self.disk.low(&self.root) {
            self.id = None;
        }
    }

    /// The boot got through: the count starts again.
    async fn booted(&mut self, data_dir: &DataDir) {
        let Some(id) = self.id.take() else { return };
        let root = data_dir.root().to_path_buf();
        let done = tokio::task::spawn_blocking(move || {
            crate::jsbuild::BootWatchdog::new(&root).record_ok(id)
        })
        .await;
        if let Ok(Err(e)) | Err(e) = done.map_err(std::io::Error::other) {
            log::warn!(target: "pidroid::agent", "the boot watchdog could not record the outcome: {e}");
        }
    }
}

impl Drop for CountedStart {
    fn drop(&mut self) {
        if let Some(id) = self.id.take().filter(|_| self.recorded) {
            if let Err(e) = crate::jsbuild::BootWatchdog::new(&self.root).forgive(id) {
                log::warn!(target: "pidroid::agent", "the boot watchdog could not take a start back: {e}");
            }
        }
    }
}

/// The boot watchdog's decision for this start ([`crate::jsbuild::BootWatchdog::begin`]): the overlay generation whose
/// start was counted (`None`: the base alone boots, or the counting could not be done, which is logged and never stops
/// the start). A generation that already failed twice is set aside here and an Inbox notice says so.
async fn watchdog_begin(
    data_dir: &DataDir,
    policy: &PolicyStore,
    disk: &crate::disk_space::DiskSpace,
) -> CountedStart {
    use crate::jsbuild::{Begun, BootWatchdog, GenerationStore};
    let root = data_dir.root().to_path_buf();
    let none = || CountedStart {
        root: root.clone(),
        id: None,
        recorded: false,
        disk: disk.clone(),
    };
    // With storage low a start is not recorded: taking it back again takes a write that may fail.
    let record = !disk.low(&root);
    let at = root.clone();
    let begun = tokio::task::spawn_blocking(move || {
        // A directory that cannot be opened is reported by the load that follows, with its own text.
        let store = GenerationStore::open(&at).ok()?;
        Some(BootWatchdog::new(&at).begin(&store, record))
    })
    .await
    .ok()
    .flatten();
    let Some(begun) = begun else { return none() };
    match begun {
        Ok(Begun::Overlay(id)) => CountedStart {
            root: root.clone(),
            id: Some(id),
            recorded: record,
            disk: disk.clone(),
        },
        Ok(Begun::BaseOnly) => none(),
        Ok(Begun::FellBack(reason)) => {
            log::error!(target: "pidroid::agent", "generation {} kept PiDroid from starting; booting the base", reason.generation);
            if let Err(e) = policy.add_notice(
                NoticeKind::SourceBootFallback,
                json!({ "generation": reason.generation }),
            ) {
                log::error!(target: "pidroid::agent", "filing the notice: {e}");
            }
            none()
        }
        Err(e) => {
            log::error!(target: "pidroid::agent", "the boot watchdog could not record this start: {e}");
            none()
        }
    }
}

/// Installs the base and seeds the source repository from it ([`crate::jsbuild::install_base`]), and returns the
/// commit of PiDroid's source this app was built from. A failure is logged and fails nothing here: [`load_js`]
/// installs the base again and reports what is wrong with it.
async fn seed_source_repository(data_dir: &DataDir, skip_sync: bool) -> Option<String> {
    let root = data_dir.root().to_path_buf();
    let installed = tokio::task::spawn_blocking(move || {
        #[cfg(feature = "test-hooks")]
        if skip_sync {
            return crate::jsbuild::install_base_unsynced(&root);
        }
        let _ = skip_sync;
        crate::jsbuild::install_base(&root)
    });
    match installed.await {
        Ok(Ok(base)) => return Some(base.manifest.repo_commit),
        Ok(Err(e)) => log::error!(target: "pidroid::agent", "installing the base: {e}"),
        Err(e) => log::error!(target: "pidroid::agent", "installing the base: {e}"),
    }
    None
}

/// Moves the source folder to the version installed, or leaves the Inbox item saying why not owed
/// ([`crate::jsbuild::follow`]), and says in `/resources` which commit that version is. Nothing here fails the start.
async fn follow_source_folder(
    data_dir: &DataDir,
    repo_commit: String,
    disk: &crate::disk_space::DiskSpace,
) {
    let (root, vfs_root) = (data_dir.root().to_path_buf(), data_dir.vfs_root());
    let disk = disk.clone();
    let done = tokio::task::spawn_blocking(move || {
        if let Err(e) = crate::resources::write_source_info(&vfs_root, &repo_commit) {
            log::error!(target: "pidroid::agent", "writing which source this app was built from: {e}");
        }
        let started = Instant::now();
        let followed = crate::jsbuild::follow::follow(&root, &vfs_root.join("files"), &repo_commit, &disk);
        log::info!(target: "pidroid::jsbuild", "source folder: follow_ms={}", started.elapsed().as_millis());
        if let Err(e) = followed {
            log::error!(target: "pidroid::agent", "moving the source folder to the new version: {e}");
        }
    })
    .await;
    if let Err(e) = done {
        log::error!(target: "pidroid::agent", "moving the source folder to the new version: {e}");
    }
}

/// Reconciles the active overlay generation with the installed base ([`crate::jsbuild::reconcile_on_start`]) and files the
/// one Inbox item an update owes, if any: the reconciliation's, or else the one for a source folder that stayed behind.
/// Nothing here fails the start: a reconciliation that cannot finish leaves the old generation active, and the load that
/// follows reports what is wrong with it (the next start tries again).
async fn reconcile_after_update(
    data_dir: &DataDir,
    candidate_env: Arc<crate::jsbuild::CandidateEnv>,
    status: crate::jsbuild::JsStatusHub,
    policy: &PolicyStore,
    disk: &crate::disk_space::DiskSpace,
) {
    let root = data_dir.root().to_path_buf();
    let evaluator = Arc::new(ShowingCheck {
        env: candidate_env,
        status,
    });
    let report = match crate::jsbuild::reconcile_on_start(
        &root,
        evaluator,
        Arc::new(crate::broker::SystemClock),
        disk.clone(),
    )
    .await
    {
        Ok(report) => report,
        Err(e) => {
            log::error!(target: "pidroid::agent", "reconciling PiDroid's code edits with the update: {e}");
            None
        }
    };
    if let Some(mut detail) = report.and_then(|r| r.notice_detail()) {
        // The item for changes carried over says more when the source folder does not have them.
        if detail["result"] == "applied" {
            let vfs_files = data_dir.vfs_root().join("files");
            let rebased = detail["rebased"].as_str().map(str::to_string);
            let current = tokio::task::spawn_blocking(move || {
                rebased.is_some_and(|r| crate::jsbuild::follow::is_current(&vfs_files, &r))
            })
            .await
            .unwrap_or(false);
            detail["current"] = current.into();
        }
        match policy.add_source_update_notice(detail) {
            Ok(_) => {
                // Filed: the record that it was owed goes. A cut between the two files it again, once more. The item
                // says how to catch up, so none is owed for the source folder.
                let at = root.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    crate::jsbuild::follow::clear_notice(&at);
                    crate::jsbuild::clear_notice_record(&at);
                })
                .await;
            }
            Err(e) => log::error!(target: "pidroid::agent", "filing the notice: {e}"),
        }
        return;
    }
    // A check still to come has its own item: the folder's waits for it.
    if crate::jsbuild::check_waiting(&root).is_some() {
        return;
    }
    let Some(detail) = crate::jsbuild::follow::owed_notice(&root) else {
        return;
    };
    match policy.add_notice(NoticeKind::SourceUpdate, detail) {
        Ok(_) => {
            let _ =
                tokio::task::spawn_blocking(move || crate::jsbuild::follow::clear_notice(&root))
                    .await;
        }
        Err(e) => log::error!(target: "pidroid::agent", "filing the notice: {e}"),
    }
}

/// The check of carried-over edits, shown on the progress screen: it builds and tries them, which takes a while.
struct ShowingCheck {
    env: Arc<crate::jsbuild::CandidateEnv>,
    status: crate::jsbuild::JsStatusHub,
}

#[async_trait::async_trait]
impl crate::jsbuild::Evaluate for ShowingCheck {
    async fn evaluate(
        &self,
        staged: &crate::jsbuild::StagedSource,
        store: &crate::jsbuild::GenerationStore,
        base_commit: &str,
        base: &pidroid_bundle::Tree,
    ) -> crate::jsbuild::CandidateReport {
        self.status.set(crate::jsbuild::JsStatus::Building(
            crate::jsbuild::Phase::CheckingEdits,
        ));
        self.env.evaluate(staged, store, base_commit, base).await
    }
}

/// Loads PiDroid's JavaScript for [`Agent::start`]: installs the base (`<data>/js/base`), opens
/// the bytecode cache (`<data>/js/cache`) and runs [`crate::jsbuild::load_effective`] on the base
/// tree, reporting its phases on `cfg.js_status`. Everything that goes wrong is an
/// [`AgentError::JsBuild`] with the user's text, also shown as the status's `Failed`. The last of the result says whether
/// the build is the base's, read from the bytecode cache (the one that came with the APK, compiled on another machine,
/// may be one this phone's runtime refuses: [`Agent::start`] then drops it and builds once).
async fn load_js(
    cfg: JsInputs,
    data_dir: &DataDir,
) -> Result<(Arc<BundleCode>, Arc<crate::jsbuild::Derived>, String, bool), AgentError> {
    use crate::jsbuild::{install_base_unseeded, BytecodeCache, JsStatus, PipelineEnv};
    let status = cfg.status.clone();
    let fail = |message: String, retryable: bool| {
        status.set(JsStatus::Failed {
            message: message.clone(),
            retryable,
        });
        AgentError::JsBuild { message, retryable }
    };
    // An unusable data directory is the one failure a retry cannot fix (AGENTS.md, "Data compatibility";
    // the error says to delete it); the others (a full disk) might.
    let io_failure = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::InvalidData => fail(e.to_string(), false),
        _ => fail(
            format!("PiDroid could not prepare its JavaScript on this phone: {e}"),
            true,
        ),
    };
    status.set(JsStatus::Building(crate::jsbuild::Phase::Checking));
    let root = data_dir.root().to_path_buf();
    let started = std::time::Instant::now();
    // What the cache is asked for is the effective tree's hash, made from the base manifest's SHA-256s and the active
    // overlay's entries: no base file is read or hashed on a hit. The files are read, and checked against those
    // digests, only when the cache misses (`load_effective_lazy`).
    let (base, overlay, tree_hash, cache) = tokio::task::spawn_blocking(move || {
        // The start seeded the source repository already ([`seed_source_repository`]).
        let base = install_base_unseeded(&root)?;
        let installed = started.elapsed();
        let cache = BytecodeCache::open(&root.join("js").join("cache"))?;
        let overlay = active_overlay(&root)?;
        let digests = effective_digests(&base, overlay.as_ref())?;
        let tree_hash = pidroid_bundle::tree_hash_of_digests(&digests);
        log::info!(
            target: "pidroid::jsbuild",
            "js load: install_base_ms={} identity_ms={}",
            installed.as_millis(),
            (started.elapsed() - installed).as_millis()
        );
        Ok::<_, std::io::Error>((base, overlay, tree_hash, cache))
    })
    .await
    .map_err(|e| fail(format!("preparing PiDroid's JavaScript failed: {e}"), true))?
    .map_err(io_failure)?;
    let quickjs = base.manifest.quickjs.clone();
    let base_alone = overlay.is_none();
    let (converter, compiler) = cfg.pipeline();
    let env = PipelineEnv {
        converter,
        compiler,
        cache: Arc::new(cache),
        rolldown: pidroid_bundle::ROLLDOWN_VERSION.to_string(),
        quickjs,
        interface: INTERFACE_VERSION,
    };
    let pipeline = std::time::Instant::now();
    let out = status
        .load_lazy(&env, tree_hash, move || {
            let damaged = |e: std::io::Error| match e.kind() {
                std::io::ErrorKind::InvalidData => {
                    crate::jsbuild::PipelineError::Damaged(e.to_string())
                }
                _ => crate::jsbuild::PipelineError::Disk(e.to_string()),
            };
            let tree = base.load_tree_verified().map_err(damaged)?;
            match overlay {
                None => Ok(tree),
                Some((id, overlay)) => overlay
                    .apply(&tree)
                    .map_err(|e| crate::jsbuild::PipelineError::Damaged(unfit_overlay(id, &e))),
            }
        })
        .await;
    log::info!(target: "pidroid::jsbuild", "js load: pipeline_ms={}", pipeline.elapsed().as_millis());
    match out {
        Ok(loaded) => Ok((
            Arc::new(BundleCode::new(loaded.entry, loaded.chunks)),
            loaded.derived,
            loaded.key.dir_name(),
            loaded.from_cache && base_alone,
        )),
        // `load` already set the status.
        Err(e) => Err(AgentError::JsBuild {
            message: e.to_string(),
            retryable: e.retryable(),
        }),
    }
}

/// The active generation's overlay (none when the base alone is active). A generation that cannot be read is an
/// `InvalidData` error whose text points to the failure screen's rollback button and Settings, which can still go back to the original code with the
/// agent down.
fn active_overlay(
    root: &std::path::Path,
) -> std::io::Result<Option<(u64, crate::jsbuild::Overlay)>> {
    use crate::jsbuild::{GenerationStore, JsDirError};
    let store = GenerationStore::open(root).map_err(|e| match e {
        JsDirError::Incompatible => {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        }
        JsDirError::Io(m) => std::io::Error::other(m),
    })?;
    match store.read_active() {
        Ok(active) => Ok(active.map(|(id, overlay, _)| (id, overlay))),
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "the active generation is unreadable: {e}");
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("PiDroid's saved code changes cannot be read. {GO_BACK}"),
            ))
        }
    }
}

const GO_BACK: &str = "To start PiDroid again, go back to the original code with the button on this screen, or in Settings under PiDroid's own code. Your conversations and settings are kept.";

/// The user's text for an overlay that does not apply to this base.
fn unfit_overlay(id: u64, e: &crate::jsbuild::OverlayError) -> String {
    log::error!(target: "pidroid::jsbuild", "generation {id} does not apply to the base: {e}");
    format!(
        "PiDroid's saved code changes (version {id}) do not fit this version of PiDroid. {GO_BACK}"
    )
}

/// The files' SHA-256s of the tree PiDroid runs: the base manifest's with the active overlay applied (the base's
/// alone when none is active).
fn effective_digests(
    base: &crate::jsbuild::BaseTree,
    overlay: Option<&(u64, crate::jsbuild::Overlay)>,
) -> std::io::Result<std::collections::BTreeMap<String, [u8; 32]>> {
    let digests = base.manifest.digests()?;
    match overlay {
        None => Ok(digests),
        Some((id, overlay)) => overlay.apply_digests(&digests).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, unfit_overlay(*id, &e))
        }),
    }
}

impl Agent {
    /// Starts the runtime, loads the bundle and boots the harness (which recovers any work
    /// interrupted in an earlier process).
    pub async fn start(cfg: AgentConfig) -> Result<Self, AgentError> {
        let (disk, root) = (cfg.disk.clone(), cfg.data_dir.clone());
        let status = cfg.js_status.clone();
        // A retry may end before it loads any code, so it cannot count on the load to clear this.
        status.set(crate::jsbuild::JsStatus::Idle);
        match Self::start_here(cfg).await {
            Err(e) if storage_may_be_why(&e) && disk.low(&root) => {
                log::error!(target: "pidroid::agent", "the start failed with storage low: {e}");
                // The failed-load screen shows it, with its Retry.
                status.set(crate::jsbuild::JsStatus::Failed {
                    message: AgentError::StorageFull.to_string(),
                    retryable: true,
                });
                Err(AgentError::StorageFull)
            }
            started => started,
        }
    }

    async fn start_here(cfg: AgentConfig) -> Result<Self, AgentError> {
        if !cfg.origin_rewrites.is_empty() && !cfg!(feature = "test-hooks") {
            return Err(AgentError::OriginRewriteUnsupported);
        }
        if let Some((_, to)) = cfg
            .origin_rewrites
            .iter()
            .find(|(_, to)| !is_loopback_origin(to))
        {
            return Err(AgentError::OriginRewriteNotLoopback(to.clone()));
        }
        boot_phases_start();
        #[cfg(feature = "test-hooks")]
        crate::jsbuild::repo::debug_skip(cfg.debug_skip_source_repo);
        let js_inputs = JsInputs::of(&cfg);
        // What a proposed source change is built and smoke tested with (`source_propose`).
        let candidate_env = {
            let (converter, compiler) = js_inputs.pipeline();
            Arc::new(crate::jsbuild::CandidateEnv::new(
                converter,
                compiler,
                cfg.sandbox.clone(),
            ))
        };
        let data_dir = Arc::new(DataDir::open(cfg.data_dir)?);
        boot_phase("data_dir");
        // W10: before any runtime opens `harness.db` (the child is spawned further down), back
        // it up if this build's Durable (the core's own constant, never the child's answer) is
        // not the one that last opened it.
        {
            let dir = data_dir.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                crate::backup::backup_before_upgrade(
                    &dir,
                    pidroid_runtime::bundle::DURABLE_VERSION,
                    crate::disk_space::free_bytes,
                )
            })
            .await
            .map_err(|e| crate::backup::BackupError::Io(e.to_string()))??;
            if let crate::backup::BackupOutcome::BackedUp { from, bytes, .. } = &outcome {
                log::info!(
                    target: "pidroid::agent",
                    "backed up harness.db ({bytes} bytes) before Pi Durable {} replaces {}",
                    pidroid_runtime::bundle::DURABLE_VERSION,
                    from.as_deref().unwrap_or("an unknown version"),
                );
            }
        }
        boot_phase("backup");
        #[cfg(feature = "test-hooks")]
        let skip_sync = cfg.debug_skip_resources_sync;
        #[cfg(not(feature = "test-hooks"))]
        let skip_sync = false;
        install_bundled_resources(&data_dir, skip_sync).await;
        boot_phase("resources");
        let policy = PolicyStore::in_data_dir(data_dir.clone())?;
        let skills = crate::skills::Skills::open(&data_dir.config_dir(), &data_dir.vfs_root())?;
        // A fetch cut off with the process left its folder.
        let _ = std::fs::remove_dir_all(
            data_dir
                .vfs_root()
                .join(skill_fetch::FETCH_DIR.trim_start_matches('/')),
        );
        // So did a user job.
        let _ = std::fs::remove_dir_all(
            data_dir
                .vfs_root()
                .join(crate::broker::JOB_ROOT.trim_start_matches('/')),
        );
        let secrets = Arc::new(SecretStore::open(
            data_dir.secrets_file(),
            cfg.cipher,
            policy.clone(),
        ));
        // No provider is needed to start (C21): without a usable one, only what calls a model is refused. An
        // unreadable `providers.json` fails the start rather than leave a provider's reach unknown.
        let bindings = secrets.bindings_with_values()?;
        let stored = secrets.list()?;
        let customs = CustomStore::open(&data_dir.config_dir())?
            .providers()
            .to_vec();
        // PiDroid's JavaScript: the base in `<data>/js/base`, built and compiled, or read from the
        // bytecode cache. A failure here is reported
        // to the UI and fails the start, and the user's retry comes back through here.
        // The boot watchdog first: an overlay generation that already kept the app from starting twice
        // in a row is set aside here, so the load below builds the base.
        // The start it counted stands only once the code has run (its build described itself, or the runtime booted it);
        // any other way out of this function takes the count back when `counted` drops.
        // After an APK update the installed commits are replayed onto the new base first: a clean replay that passes
        // its check becomes a new generation, anything else leaves the base to boot alone. It is not a boot, so the
        // watchdog does not see it.
        // The source repository (the store and the working copy) is seeded first: it comes from the base's shipped
        // pack, and the reconciliation reads the store.
        let repo_commit = seed_source_repository(&data_dir, skip_sync).await;
        if let Some(repo_commit) = &repo_commit {
            follow_source_folder(&data_dir, repo_commit.clone(), &cfg.disk).await;
        }
        reconcile_after_update(
            &data_dir,
            candidate_env.clone(),
            cfg.js_status.clone(),
            &policy,
            &cfg.disk,
        )
        .await;
        let mut counted = watchdog_begin(&data_dir, &policy, &cfg.disk).await;
        let (js_code, derived, build_key, cached_base) =
            match load_js(js_inputs.clone(), &data_dir).await {
                Ok(loaded) => loaded,
                Err(e) => {
                    // A build that could not be made right now (a converter timeout, a full disk) is not the code's fault;
                    // any other failure of the load is the code's (it did not build, compile or describe).
                    if !matches!(
                        e,
                        AgentError::JsBuild {
                            retryable: true,
                            ..
                        }
                    ) {
                        counted.keep();
                    }
                    return Err(e);
                }
            };
        boot_phase("js_pipeline");
        // The registry, import map, tool views and skills are this build's own (never files the APK was built with);
        // set before any extension loads or any view is read. The skills go under `/resources/skills`, after the
        // bundled resources (which replace the whole directory) and stamped by the build.
        crate::jsbuild::DerivedRegistry::global().set(derived.clone());
        install_build_skills(&data_dir, &derived, &build_key, skip_sync).await;
        boot_phase("js_skills");
        let surfaces = Arc::new(SurfaceStore::open(&data_dir.db_dir())?);
        // A store whose sweep failed (a malformed row, an unreadable directory) loads no
        // extensions, with a notice; it never fails the start.
        let (extensions, extensions_unreadable) =
            match ExtensionStore::new(data_dir.clone(), policy.clone()) {
                Ok(store) => (store, None),
                Err(e) => {
                    log::error!(target: "pidroid::agent", "extension store: {e}");
                    (
                        ExtensionStore::unswept(data_dir.clone(), policy.clone()),
                        Some(e.to_string()),
                    )
                }
            };
        let extensions = Arc::new(extensions);
        let packages = match cfg.packages.get() {
            Some(store) => Some(store.clone()),
            // Without it only extensions with packages do not work.
            None => match PackageStore::open(data_dir.packages_dir(), None, cfg.disk.clone()) {
                Ok(store) => Some(cfg.packages.get_or_init(|| Arc::new(store)).clone()),
                Err(e) => {
                    log::error!(target: "pidroid::agent", "opening the package store: {e}");
                    None
                }
            },
        };
        let root = data_dir.root().to_path_buf();
        // Installed by the JS load already.
        let base =
            tokio::task::spawn_blocking(move || crate::jsbuild::install_base_unseeded(&root))
                .await
                .map_err(std::io::Error::other)
                .and_then(|base| base)
                .map_err(|e| AgentError::Io(format!("reading the installed source: {e}")))?;
        let builds = BuildDeps {
            packages,
            base: Arc::new(base),
            converter: cfg.converter.clone(),
        };
        if let Some(packages) = &builds.packages {
            extensions.attach_packages(packages.clone());
        }
        // Extension skills (plan 2d Task 7): the skills of the active versions are listed, and
        // an install records the ones its card showed in full.
        skills.attach_extensions(extensions.clone());
        skills.attach_proposals(policy.clone());
        let transpile = Arc::new(TranspileCache::new(
            data_dir.ext_js_cache_dir(),
            cfg.converter.clone(),
        ));
        let tests = ExtTests::new(cfg.sandbox.clone(), transpile.clone(), js_code.clone());
        #[cfg(feature = "test-hooks")]
        tests.debug_hold(cfg.debug_ext_tests_hold);
        #[cfg(feature = "test-hooks")]
        let tests = match cfg.debug_ext_tests_wall {
            Some(wall) => tests.with_limits(crate::runtime::SandboxLimits {
                wall,
                ..crate::runtime::SandboxLimits::default()
            }),
            None => tests,
        };
        let tests = Arc::new(tests);
        // The routes, and the providers `model:<id>` is allowed for, from the registry; every
        // change through `Agent::secrets` or `Agent::apply_providers` rebuilds both.
        let registry = Registry::new(customs, current_ext_providers(&extensions), stored);
        let bindings = registry.live_bindings(bindings);
        let model_routes = EgressRoutes::new(registry.routes());
        let defaults = Defaults {
            model_providers: std::sync::RwLock::new(Arc::new(registry.routed())),
            ..Defaults::default()
        };
        let broker = Broker::new(policy.clone(), defaults, cfg.clock.clone());
        // The working copy's write grant, owed once after the copy was created.
        if let Err(e) = crate::jsbuild::repo::ensure_grant(
            data_dir.root(),
            &data_dir.vfs_root().join("files"),
            &broker.admin(),
        ) {
            log::error!(target: "pidroid::agent", "granting writes to the source working copy: {e}");
        }
        // A `net` card names the saved keys on its origin, read from the live bindings (C22).
        let egress_secrets = EgressSecrets::new(bindings);
        let live = egress_secrets.clone();
        broker.set_key_notes(Arc::new(move |origin: &str| {
            key_note_names(&live.bindings(), |o| o == origin)
        }));
        // The MCP endpoints egress matches (plan 2e Task 4); an unreadable store fails the
        // start rather than leave a server's URL unchecked.
        let mcp_store = crate::mcp::McpStore::open(&data_dir.config_dir())?;
        debug_assert!(
            Arc::ptr_eq(cfg.anytype.mcp(), &cfg.mcp),
            "AgentConfig.anytype must install into AgentConfig.mcp"
        );
        // The Anytype link takes the store's server before the first boot attaches it (F5).
        cfg.anytype
            .configure(AnytypeServer::of_store(&mcp_store.servers()));
        cfg.mcp.replace_servers(&mcp_store.servers());
        cfg.mcp
            .attach_broker(&broker, &data_dir.config_dir(), &policy);
        let budget = ModelBudget::new(policy.clone(), cfg.clock.clone());
        // The sign-in refresher (C5); its `on_change` reaches the agent once it exists.
        let agent_ref: Arc<std::sync::OnceLock<AgentRef>> = Arc::default();
        let core = cfg
            .core_runtime
            .unwrap_or_else(tokio::runtime::Handle::current);
        let auth_http = match cfg.auth_http {
            Some(h) => h,
            None => {
                #[cfg(feature = "test-hooks")]
                let dns = cfg.debug_dns_overrides.clone();
                #[cfg(not(feature = "test-hooks"))]
                let dns = Vec::new();
                Arc::new(crate::egress::auth_http::AuthHttp::new(
                    cfg.origin_rewrites.clone(),
                    dns,
                ))
            }
        };
        let tokens = Refresher::new(
            secrets.clone(),
            auth_http,
            policy.clone(),
            cfg.clock.clone(),
            core.clone(),
            credentials_changed(agent_ref.clone(), core),
            cfg.mcp.clone(),
        );
        let anytype_hook = Arc::new(AgentAnytypeHook::new(Arc::downgrade(&policy)));
        // The source change the user was asked about, or approved, before the last process ended. After
        // the reconciliation above, which can change what it is based on.
        let source_proposals = Arc::new(crate::jsbuild::SourceProposals::persistent(
            policy.clone(),
            data_dir.diff_cache_dir(),
        ));
        let unfinished_proposal = {
            let (root, proposals, policy) = (
                data_dir.root().to_path_buf(),
                source_proposals.clone(),
                policy.clone(),
            );
            tokio::task::spawn_blocking(move || {
                crate::jsbuild::proposal_recovery::recover(&root, &proposals, &|why| {
                    notice_proposal(&policy, NoticeKind::SourceProposalDropped, why)
                })
            })
            .await
            .unwrap_or_default()
        };
        let settings = Settings {
            tokens,
            mcp: cfg.mcp,
            anytype: cfg.anytype,
            anytype_hook,
            diag: Diag::new(policy.clone(), HARNESS_DB),
            policy,
            broker,
            budget,
            secrets,
            surfaces,
            clock: cfg.clock,
            egress_secrets,
            model_routes,
            customs: Arc::new(std::sync::RwLock::new(registry.customs)),
            providers_stale: tokio::sync::Mutex::new(false),
            providers_dirty: std::sync::atomic::AtomicBool::new(false),
            data_dir,
            origin_rewrites: cfg.origin_rewrites,
            limits: cfg.limits,
            retry_base_delay_ms: cfg.retry_base_delay_ms,
            runtime_factory: cfg.runtime_factory,
            storage_backoff: cfg.storage_backoff,
            close_timeout: cfg.close_timeout,
            wake: Arc::new(watch::Sender::new(WakeState::IDLE)),
            scheduling_paused: std::sync::atomic::AtomicBool::new(false),
            #[cfg(feature = "test-hooks")]
            debug_hold_boot: std::sync::Mutex::new(None),
            ext_load_timeout: {
                #[cfg(feature = "test-hooks")]
                let t = cfg.debug_ext_load_timeout.unwrap_or(EXT_LOAD_TIMEOUT);
                #[cfg(not(feature = "test-hooks"))]
                let t = EXT_LOAD_TIMEOUT;
                t
            },
            code_started: std::sync::atomic::AtomicBool::new(false),
            code_refused: std::sync::atomic::AtomicBool::new(false),
            boot_timeout: {
                #[cfg(feature = "test-hooks")]
                let t = cfg.debug_boot_timeout.unwrap_or(BOOT_TIMEOUT);
                #[cfg(not(feature = "test-hooks"))]
                let t = BOOT_TIMEOUT;
                t
            },
            #[cfg(feature = "test-hooks")]
            debug_lose_set_paused: std::sync::atomic::AtomicBool::new(false),
            ui_window: Arc::new(watch::Sender::new(None)),
            conversations: Arc::new(watch::Sender::new(None)),
            // Root is never selected (plan 2a Task 0): without a kept selection the runtime picks.
            selected: std::sync::Mutex::new(
                cfg.conversation.filter(|id| visible_conversation_id(id)),
            ),
            #[cfg(feature = "test-hooks")]
            ui_window_min: cfg.debug_ui_window_min,
            #[cfg(not(feature = "test-hooks"))]
            ui_window_min: None,
            #[cfg(feature = "test-hooks")]
            wake_recheck_ms: cfg.debug_wake_recheck_ms,
            #[cfg(not(feature = "test-hooks"))]
            wake_recheck_ms: None,
            #[cfg(feature = "test-hooks")]
            debug_tools: cfg.debug_tools,
            #[cfg(not(feature = "test-hooks"))]
            debug_tools: false,
            #[cfg(feature = "test-hooks")]
            debug_mcp_off: cfg.debug_mcp_off,
            #[cfg(not(feature = "test-hooks"))]
            debug_mcp_off: false,
            shared: cfg.shared,
            awake: cfg.awake.clone(),
            converter: cfg.converter,
            codemode_spawner: cfg.codemode_spawner,
            #[cfg(feature = "test-hooks")]
            codemode_compute_ms: cfg
                .debug_codemode_compute_ms
                .unwrap_or(wire::CODEMODE_COMPUTE_MS),
            #[cfg(not(feature = "test-hooks"))]
            codemode_compute_ms: wire::CODEMODE_COMPUTE_MS,
            #[cfg(feature = "test-hooks")]
            prepare_timeout: cfg
                .debug_prepare_timeout
                .unwrap_or(crate::images::PREPARE_TIMEOUT),
            #[cfg(not(feature = "test-hooks"))]
            prepare_timeout: crate::images::PREPARE_TIMEOUT,
            #[cfg(feature = "test-hooks")]
            convert_timeout: cfg
                .debug_convert_timeout
                .unwrap_or(crate::html_text::CONVERT_TIMEOUT),
            #[cfg(not(feature = "test-hooks"))]
            convert_timeout: crate::html_text::CONVERT_TIMEOUT,
            codemode_limits: wire::VmLimits {
                #[cfg(feature = "test-hooks")]
                interrupt_budget: cfg
                    .codemode_budget
                    .unwrap_or(wire::CODEMODE_INTERRUPT_BUDGET),
                ..wire::VmLimits::default()
            },
            device: cfg.device,
            rate_windows: cfg.rate_windows,
            run_notices: cfg.run_notices.clone(),
            ext_commands: cfg.ext_commands.clone(),
            media: {
                let cache = crate::media::MediaCache::new(cfg.cache_dir.join("media"), {
                    #[cfg(feature = "test-hooks")]
                    let cap = cfg
                        .debug_media_cache_bytes
                        .unwrap_or(crate::media::CACHE_BYTES);
                    #[cfg(not(feature = "test-hooks"))]
                    let cap = crate::media::CACHE_BYTES;
                    cap
                });
                #[cfg(feature = "test-hooks")]
                let cache = match cfg.debug_image_fetch_timeout {
                    Some(t) => cache.with_image_fetch_timeout(t),
                    None => cache,
                };
                cache
            },
            #[cfg(feature = "test-hooks")]
            cwd: cfg.debug_cwd,
            #[cfg(not(feature = "test-hooks"))]
            cwd: None,
            #[cfg(feature = "test-hooks")]
            watch_backend: if cfg.debug_watch_polling {
                WatchBackend::Polling
            } else {
                WatchBackend::Native
            },
            #[cfg(not(feature = "test-hooks"))]
            watch_backend: WatchBackend::Native,
            js_code: std::sync::RwLock::new(js_code.clone()),
            js_build: std::sync::RwLock::new(build_key.clone()),
            disk: cfg.disk.clone(),
            js_inputs: js_inputs.clone(),
            switch_lock: Arc::default(),
            closing: tokio::sync::watch::Sender::new(false),
            skip_resources_sync: skip_sync,
            #[cfg(feature = "test-hooks")]
            dns_overrides: cfg.debug_dns_overrides,
            extensions,
            skills,
            transpile,
            tests,
            builds,
            source_proposals,
            candidate_env,
            known: KnownExtensions::default(),
            ext_tools: ExtTools::default(),
            extensions_unreadable,
            extensions_skipped_noticed: std::sync::atomic::AtomicBool::new(false),
            turned_off: Default::default(),
            activation: tokio::sync::Mutex::new(()),
            activating: std::sync::Mutex::new(None),
            unattributed_trips: std::sync::atomic::AtomicU32::new(0),
            skip_extensions: std::sync::atomic::AtomicBool::new(false),
            generations: watch::Sender::new(0),
            stopped: std::sync::Mutex::default(),
            #[cfg(feature = "test-hooks")]
            boots: std::sync::atomic::AtomicU32::new(0),
        };
        boot_phase("stores");
        let mut first = build_parts(&settings, 0, &[]).await;
        // A cached base build that this phone's runtime refused or crashed on (the APK's own cache is compiled on another
        // machine, for another CPU) is dropped, and the start tries once more with a build made here.
        if let (Err(e), true) = (&first, cached_base) {
            // Only when the runtime refused the bytecode itself (a spawn or handshake failure says nothing about it).
            if settings
                .code_refused
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                log::error!(
                    target: "pidroid::jsbuild",
                    "the runtime failed on the cached base build {build_key} ({e}); it is dropped and built again"
                );
                let dir = settings
                    .data_dir
                    .root()
                    .join("js")
                    .join("cache")
                    .join(&build_key);
                let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(dir)).await;
                if let Ok((code, derived, key, _)) =
                    load_js(js_inputs.clone(), &settings.data_dir).await
                {
                    *settings.js_code.write().unwrap_or_else(|e| e.into_inner()) = code.clone();
                    *settings.js_build.write().unwrap_or_else(|e| e.into_inner()) = key.clone();
                    settings.tests.set_bundle(code);
                    crate::jsbuild::DerivedRegistry::global().set(derived.clone());
                    install_build_skills(&settings.data_dir, &derived, &key, skip_sync).await;
                    first = build_parts(&settings, 0, &[]).await;
                }
            }
        }
        let parts = match first {
            Ok(p) => p,
            Err(e) => {
                // Failing before the runtime was handed the code (it did not spawn) is not the code's fault.
                if settings
                    .code_started
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    counted.keep();
                }
                // No agent will close it: unbind Anytype now.
                settings.anytype.detach();
                return Err(e);
            }
        };
        // The runtime loaded the bundle, passed the interface and host checks and answered `boot`.
        counted.booted(&settings.data_dir).await;
        // O4: the oldest staged media go at start too.
        let media = settings.media.clone();
        let _ = tokio::task::spawn_blocking(move || media.evict()).await;
        boot_phase("after_boot");
        let settings = Arc::new(settings);
        let parts = Arc::new(RwLock::new(parts));
        let _ = agent_ref.set(Arc::downgrade(&settings));
        // From now on the link's endpoint changes reach the runtime; one that came during the
        // first boot is told now.
        let _ = settings.anytype_hook.parts.set(Arc::downgrade(&parts));
        // A server that changes into `NeedsSignIn` leaves the runtime at once (Phase 5 Task 11).
        let hook = Arc::downgrade(&settings.anytype_hook);
        settings.mcp.set_nudge(Some(Arc::new(move || {
            if let Some(hook) = hook.upgrade() {
                hook.mcp_changed("an MCP server needs a sign-in");
            }
        })));
        // Whether or not an endpoint is installed now: a loss meanwhile is a change too
        // (`mcpChanged` is cheap and idempotent).
        settings.anytype_hook.endpoint_changed();
        let recovery = tokio::spawn(recover(
            settings.diag.clone(),
            Arc::downgrade(&settings),
            Arc::downgrade(&parts),
        ));
        // Here, not in `build_parts`: a runtime restart starts no second pass (a version the
        // pass loaded has its stamp, so the rebuild loads it).
        let (retests_done, _done) = watch::channel(());
        let pass = retest_pass(Arc::downgrade(&settings), Arc::downgrade(&parts));
        // Sends once the pass ran to its end; a pass that is aborted drops the sender unsent.
        let retests = tokio::spawn(async move {
            pass.await;
            retests_done.send_replace(());
        });
        let waiting = tokio::spawn(push_waiting(
            settings.broker.subscribe_waiting(),
            Arc::downgrade(&parts),
        ));
        let deaths = tokio::spawn(watch_deaths(
            Arc::downgrade(&settings),
            Arc::downgrade(&parts),
        ));
        let turns = Arc::new(watch::Sender::new(Default::default()));
        let installer = tokio::spawn(install_when_approved(
            Arc::downgrade(&settings),
            Arc::downgrade(&parts),
            turns.clone(),
            unfinished_proposal,
        ));
        Ok(Self {
            settings,
            parts,
            recovery,
            retests,
            waiting,
            deaths,
            turns,
            installer,
            retests_done: _done,
            #[cfg(feature = "test-hooks")]
            hold_resume: std::sync::Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            stop_restart_delay: std::sync::Mutex::new(None),
        })
    }

    /// Where the agent's storage stands.
    pub fn state(&self) -> AgentState {
        self.settings.diag.state()
    }

    /// What the harness needs next, as the runtime last reported it (each Durable `onWake`)
    /// or [`Agent::resume`] last returned; starts at [`WakeState::IDLE`]. A hint from the
    /// untrusted runtime: use it only to schedule wakes.
    ///
    /// The runtime's `wake_changed` reports and the value `resume` publishes are not ordered
    /// with each other: a report sent just before `resume` returns may land after it. The next
    /// `onWake` corrects it. `App` caps the awake time it allows from these hints
    /// ([`crate::waker::AWAKE_CAP_MS`] with no UI attached).
    pub fn wake_state(&self) -> watch::Receiver<WakeState> {
        self.settings.wake.subscribe()
    }

    /// The runtime's latest view of the selected conversation (`ui_conversation`), parsed and
    /// capped, naming its conversation; `None` before the first push. It survives runtime
    /// restarts. Untrusted: for the conversation view only.
    pub fn ui_window(&self) -> watch::Receiver<Option<Arc<UiPush>>> {
        self.settings.ui_window.subscribe()
    }

    /// The conversation list as the runtime last pushed it (`ui_conversations`): cleaned,
    /// pinned rows first, then the most recently updated; `None` before the first push. It
    /// survives runtime restarts. Untrusted display data.
    pub fn watch_conversations(&self) -> watch::Receiver<Option<Arc<Vec<UiConversationMeta>>>> {
        self.settings.conversations.subscribe()
    }

    /// Up to `limit` (at most [`MAX_PUSH_ENTRIES`]) entries of conversation `conversation`
    /// (default: the one the feed shows) before entry `id`, oldest first and capped, and whether
    /// older ones exist.
    pub async fn entries_before(
        &self,
        id: &str,
        limit: usize,
        conversation: Option<&str>,
    ) -> Result<(Vec<FeedEntry>, bool), AgentError> {
        if !valid_entry_id(id) {
            return Err(AgentError::BadResult(format!(
                "BadHandle: entry id {id:?} is not a decimal entry id"
            )));
        }
        check_conversation_id(conversation)?;
        let limit = limit.min(MAX_PUSH_ENTRIES);
        let v = self
            .call("entriesBefore", json!([id, limit, conversation]))
            .await?;
        let page = FeedPage::parse(&v).map_err(AgentError::BadResult)?;
        Ok((page.entries, page.more))
    }

    /// Up to `limit` (at most [`MAX_PUSH_ENTRIES`]) entries of conversation `conversation`
    /// after entry `id`, oldest first and capped, and whether newer ones exist.
    pub async fn entries_after(
        &self,
        id: &str,
        limit: usize,
        conversation: &str,
    ) -> Result<(Vec<FeedEntry>, bool), AgentError> {
        if !valid_entry_id(id) {
            return Err(AgentError::BadResult(format!(
                "BadHandle: entry id {id:?} is not a decimal entry id"
            )));
        }
        check_conversation_id(Some(conversation))?;
        let limit = limit.min(MAX_PUSH_ENTRIES);
        let v = self
            .call("entriesAfter", json!([id, limit, conversation]))
            .await?;
        let page = FeedPage::parse(&v).map_err(AgentError::BadResult)?;
        Ok((page.entries, page.more))
    }

    /// A piece of the whole text of the item made of entries `ids` of conversation
    /// `conversation` (`call_id`: a tool row), from `offset` (`entryText` in the runtime).
    pub(crate) async fn entry_text(
        &self,
        conversation: &str,
        ids: &[String],
        call_id: Option<&str>,
        offset: i64,
    ) -> Result<UiEntryText, AgentError> {
        check_conversation_id(Some(conversation))?;
        let v = self
            .call("entryText", json!([conversation, ids, call_id, offset]))
            .await?;
        parse_entry_text(&v, offset).map_err(AgentError::BadResult)
    }

    /// The listed conversations with a message holding every word of `query`
    /// (`searchConversations` in the runtime, which reads the transcripts).
    pub(crate) async fn search_conversations(
        &self,
        query: &str,
    ) -> Result<UiConversationSearch, AgentError> {
        let v = self.call("searchConversations", json!([query])).await?;
        parse_search(&v).map_err(AgentError::BadResult)
    }

    /// The matches of `query` in conversation `conversation` older than entry `before`, a page
    /// at a time (`conversationMatches` in the runtime).
    pub(crate) async fn conversation_matches(
        &self,
        query: &str,
        conversation: &str,
        before: &str,
    ) -> Result<UiConversationMatches, AgentError> {
        check_conversation_id(Some(conversation))?;
        let v = self
            .call("conversationMatches", json!([query, conversation, before]))
            .await?;
        parse_matches(&v).map_err(AgentError::BadResult)
    }

    /// The newest `limit` Durable reports, newest first.
    pub fn reports(&self, limit: usize) -> Result<Vec<Value>, PolicyError> {
        self.settings.diag.reports(limit)
    }

    /// Adds a host-side row of kind `kind` to the reports ring: the fields of `json` (an
    /// object; anything else is stored under `value`) with `kind` set.
    pub fn report(&self, kind: &str, json: &Value) -> Result<(), PolicyError> {
        let mut report = match json {
            Value::Object(o) => o.clone(),
            v => serde_json::Map::from_iter([("value".to_string(), v.clone())]),
        };
        report.insert("kind".into(), json!(kind));
        self.settings.diag.report(&Value::Object(report))
    }

    /// Test-only: a discarding [`Agent::stop_turn`] waits `delay` after killing the child before
    /// it restarts the runtime itself, so another caller's restart (the failed turn's) comes
    /// first.
    #[cfg(feature = "test-hooks")]
    pub fn debug_delay_stop_restart(&self, delay: Option<Duration>) {
        *self.stop_restart_delay.lock().unwrap() = delay;
    }

    /// Test-only: while `gate` is set, each [`Agent::resume`] waits for a `notify` of it
    /// before it calls the runtime.
    #[cfg(feature = "test-hooks")]
    pub fn debug_hold_resume(&self, gate: Option<Arc<tokio::sync::Notify>>) {
        *self.hold_resume.lock().unwrap() = gate;
    }

    /// Test-only: publishes `wake` as the runtime's latest report would ([`Agent::wake_state`]).
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_wake(&self, wake: WakeState) {
        self.settings.wake.send_replace(wake);
    }

    /// Test-only: the next `n` commits to Durable's database made while [`AgentState::Running`]
    /// fail with `SqlError` (`u32::MAX`: all of them); a recovery boot's commits never do.
    #[cfg(feature = "test-hooks")]
    pub fn debug_fail_storage_commits(&self, n: u32) {
        self.settings.diag.fail_commits(n, false);
    }

    /// Test-only: the next `n` commits to Durable's database fail with `SqlError`
    /// (`u32::MAX`: all of them), a recovery boot's commits included.
    #[cfg(feature = "test-hooks")]
    pub fn debug_fail_storage_commits_always(&self, n: u32) {
        self.settings.diag.fail_commits(n, true);
    }

    /// Test-only: storage recovery attempts since the count last reset.
    #[cfg(feature = "test-hooks")]
    pub fn debug_storage_attempts(&self) -> u8 {
        self.settings.diag.attempts()
    }

    /// Writes an encrypted export of the data directory to `out` while the agent runs:
    /// databases are snapshotted with the SQLite backup API, so a turn may keep writing
    /// meanwhile ([`crate::export`]). Recorded as an `Export` audit event.
    pub async fn export(&self, out: &Path, passphrase: &str) -> Result<ExportSummary, ExportError> {
        self.export_with(out, passphrase, false).await
    }

    /// [`Agent::export`], with the user's credentials in the archive when `include_keys`.
    pub async fn export_with(
        &self,
        out: &Path,
        passphrase: &str,
        include_keys: bool,
    ) -> Result<ExportSummary, ExportError> {
        let dir = self.settings.data_dir.clone();
        let (out, pass) = (out.to_path_buf(), passphrase.to_owned());
        let settings = self.settings.clone();
        let summary = tokio::task::spawn_blocking(move || {
            let keys = include_keys
                .then(|| settings.secrets.exportable())
                .transpose()
                .map_err(|e| ExportError::ExportKeys(e.to_string()))?;
            export::export_locked(&dir, &out, &pass, keys.as_ref().map(|k| k.as_slice()))
        })
        .await
        .map_err(|e| ExportError::Io(format!("export task: {e}")))??;
        export::record_export(&self.settings.policy);
        Ok(summary)
    }

    /// The capability broker (the trusted UI's link opening, [`crate::app::App::open_link`]).
    pub(crate) fn broker(&self) -> &Arc<Broker> {
        &self.settings.broker
    }

    /// The platform's device actions, if any.
    pub(crate) fn device(&self) -> Option<Arc<dyn Device>> {
        self.settings.device.clone()
    }

    /// A [`PrivateFetch`](crate::egress::PrivateFetch) over the current runtime's egress (every
    /// check of a runtime fetch applies, with a body table of its own). The parts' lock is not
    /// held after this returns.
    pub(crate) async fn private_fetch(&self) -> Result<crate::egress::PrivateFetch, AgentError> {
        let p = self.parts.read().await;
        let egress = p
            .egress
            .as_ref()
            .ok_or_else(|| AgentError::BadResult("no egress".into()))?;
        Ok(egress.private_fetch())
    }

    /// What [`crate::media::stage`] needs, taken from the current runtime's parts: its VFS and
    /// a [`PrivateFetch`](crate::egress::PrivateFetch) over its egress (every check of a
    /// runtime fetch applies, with a body table of its own), the broker, the converter and the
    /// media cache. The parts' lock is not held after this returns.
    pub(crate) async fn media_host(&self) -> Result<crate::media::MediaHost, AgentError> {
        let p = self.parts.read().await;
        let egress = p
            .egress
            .as_ref()
            .ok_or_else(|| AgentError::BadResult("no egress".into()))?;
        Ok(crate::media::MediaHost {
            vfs: p.vfs.clone(),
            fetch: egress.private_fetch(),
            broker: self.settings.broker.clone(),
            converter: self.settings.converter.clone(),
            cache: self.settings.media.clone(),
        })
    }

    /// Grant management for the trusted UI (spec §7.3: changing grants is core-only).
    pub fn grants(&self) -> GrantAdmin {
        self.settings.broker.admin()
    }

    /// What Rust knows of the configured MCP servers: their endpoints and the tools observed
    /// in their `tools/list` answers.
    pub fn mcp(&self) -> &Arc<McpState> {
        &self.settings.mcp
    }

    /// The trusted approval channel: each answer is recorded, then delivered to its parked
    /// task on the live runtime (an answer not delivered is delivered at the next boot).
    ///
    /// The channel holds the runtime only weakly: once the agent is closed or dropped, answers
    /// are recorded but not delivered (the next boot delivers them). Its broker still holds the
    /// data directory's lock until the channel is dropped.
    pub fn approvals(&self) -> ApprovalChannel {
        let parts = Arc::downgrade(&self.parts);
        let broker = self.settings.broker.clone();
        let deliver: Deliver = Arc::new(move |a: Answered| {
            let parts = parts.clone();
            let broker = broker.clone();
            async move {
                let Some(parts) = parts.upgrade() else {
                    log::info!(target: "pidroid::agent", "approval {} recorded; the agent is gone, so the next boot delivers it", a.id.0);
                    return;
                };
                // Not holding the lock while delivering, so a restart is not held up.
                let rt = parts.read().await.rt.clone();
                drop(parts);
                deliver_answer(&rt, &broker, &a, false).await;
            }
            .boxed()
        });
        ApprovalChannel::with_delivery(self.settings.broker.clone(), deliver)
    }

    /// The model budget: today's counts and the caps. Changing the caps is for the trusted UI.
    pub fn budget(&self) -> Arc<ModelBudget> {
        self.settings.budget.clone()
    }

    /// Durable's `harness.usage()`: the session's spend, `{models: {"<provider>/<model>":
    /// usage}, tools: {"<tool>": usage}}`.
    pub async fn usage(&self) -> Result<Value, AgentError> {
        self.call("usage", json!([])).await
    }

    /// Dismisses the Inbox items that say the source folder is behind once it no longer is.
    pub async fn drop_caught_up_notices(&self) -> Result<(), PolicyError> {
        let behind: Vec<i64> = self
            .notices()?
            .into_iter()
            .filter(|n| n.kind == NoticeKind::SourceUpdate && n.detail["result"] == "behind")
            .map(|n| n.id)
            .collect();
        if behind.is_empty() {
            return Ok(());
        }
        let data = self.settings.data_dir.clone();
        let caught_up = tokio::task::spawn_blocking(move || {
            crate::jsbuild::follow::caught_up(data.root(), &data.vfs_root().join("files"))
        })
        .await
        .unwrap_or(false);
        if caught_up {
            for id in behind {
                self.dismiss_notice(id)?;
            }
        }
        Ok(())
    }

    /// The Inbox notices (refusals, budgets), newest first.
    pub fn notices(&self) -> Result<Vec<Notice>, PolicyError> {
        self.settings.policy.notices()
    }

    /// [`Broker::subscribe`]: bumped when the pending approvals change. The sender ends with
    /// the agent's broker.
    pub(crate) fn broker_changes(&self) -> watch::Receiver<u64> {
        self.settings.broker.subscribe()
    }

    /// [`crate::ui_runs::RunRoutes::subscribe_inputs`]: bumped when an extension run's dialog
    /// is shown, answered or gone.
    pub(crate) fn run_input_changes(&self) -> watch::Receiver<u64> {
        self.settings.broker.runs().subscribe_inputs()
    }

    /// [`PolicyStore::subscribe_notices`]: bumped when a notice is added or dismissed.
    pub(crate) fn notice_changes(&self) -> watch::Receiver<u64> {
        self.settings.policy.subscribe_notices()
    }

    /// The newest `limit` audit rows, newest first.
    pub(crate) fn audit_page(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<AuditRecord>, PolicyError> {
        self.settings.policy.audit_page(before, limit)
    }

    /// The awake cap's pause (`App` module doc): while `paused`, the runtime arms no wake
    /// timer and its `resume` enables no scheduling, so sleeping tasks (retry backoffs, short
    /// polls) stay asleep. A task already running is not stopped (Durable has no way to pause
    /// scheduling once enabled). Kept in the settings, so a runtime that restarts boots paused;
    /// a boot also pushes the flag again once booted, so a write that raced the rebuild (its
    /// call lost to the restart) still wins. Idempotent.
    pub async fn set_scheduling_paused(&self, paused: bool) -> Result<(), AgentError> {
        self.settings
            .scheduling_paused
            .store(paused, std::sync::atomic::Ordering::SeqCst);
        #[cfg(feature = "test-hooks")]
        if self
            .settings
            .debug_lose_set_paused
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(AgentError::RuntimeRestarted);
        }
        self.call("setPaused", json!([paused])).await.map(|_| ())
    }

    /// Test-only: each extension the runtime installed, with its tool names
    /// (`debugExtensions`).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_extensions(
        &self,
    ) -> Result<std::collections::BTreeMap<String, Vec<String>>, AgentError> {
        let v = self.call("debugExtensions", json!([])).await?;
        serde_json::from_value(v.clone())
            .map_err(|e| AgentError::BadResult(format!("debugExtensions: {e}: {v}")))
    }

    /// The extensions in load order ([`ExtTools::load_order`]), which orders UI slot entries.
    pub fn ext_load_order(&self) -> Vec<String> {
        self.settings.ext_tools.load_order()
    }

    /// Test-only: the table of which extension owns each tool.
    #[cfg(feature = "test-hooks")]
    pub fn debug_ext_tools(&self) -> ExtTools {
        self.settings.ext_tools.clone()
    }

    /// Test-only: the version an extension run of `ext` would record now
    /// ([`current_run_version`]).
    #[cfg(feature = "test-hooks")]
    pub fn debug_run_version(&self, ext: &str) -> Result<Option<String>, ExtError> {
        current_run_version(&self.settings, ext)
    }

    /// Test-only: the store of pinned and slot surfaces.
    #[cfg(feature = "test-hooks")]
    pub fn debug_surfaces(&self) -> Arc<SurfaceStore> {
        self.settings.surfaces.clone()
    }

    /// Test-only: resolves once the re-test pass this agent started has finished.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_retests_done(&self) {
        let mut done = self.retests_done.clone();
        while done.changed().await.is_ok() {}
    }

    /// Test-only: makes the agent count as running a turn (`true`) or idle again (`false`), so a switch that waits for idle
    /// can be held without a real turn (which keeps the app's agent guard, and so a shutdown, waiting too).
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_busy(&self, busy: bool) {
        self.turns.send_modify(|t| {
            if busy {
                *t.entry("\u{0}busy".into()).or_default() += 1;
            } else {
                t.remove("\u{0}busy");
            }
        });
    }

    /// Test-only: how many runtimes this agent booted (one at start, one per restart).
    #[cfg(feature = "test-hooks")]
    pub fn debug_boots(&self) -> u32 {
        self.settings
            .boots
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Test-only: the runtime's own pause flag (`debugSchedulingPaused`).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_runtime_paused(&self) -> Result<bool, AgentError> {
        let v = self.call("debugSchedulingPaused", json!([])).await?;
        v.as_bool()
            .ok_or_else(|| AgentError::BadResult(format!("debugSchedulingPaused: {v}")))
    }

    /// Test-only: while set, each runtime boot, once it has read the pause flag, notifies
    /// `reached` and waits for `release`.
    #[cfg(feature = "test-hooks")]
    pub fn debug_hold_boot(&self, gate: Option<BootGate>) {
        *self.settings.debug_hold_boot.lock().unwrap() = gate;
    }

    /// Test-only: the next [`Agent::set_scheduling_paused`] loses its runtime call, as one
    /// racing a restart would.
    #[cfg(feature = "test-hooks")]
    pub fn debug_lose_next_set_paused(&self) {
        self.settings
            .debug_lose_set_paused
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Tells conversations what became of the reviews they proposed. A note for a conversation that is gone is
    /// dropped; one that cannot be delivered now stays for the next time.
    pub(crate) async fn deliver_review_notes(&self) {
        let store = self.settings.extensions.clone();
        let notes = match store.notes() {
            Ok(n) => n,
            Err(e) => return log::error!(target: "pidroid::review", "reading the notes: {e}"),
        };
        for note in notes {
            let args = json!([note.conversation, note.id, note.text, note.line]);
            match self.call("noteReview", args).await {
                Ok(_) => {}
                Err(AgentError::Runtime(RuntimeError::Js(m))) if m.contains("NotFound:") => {}
                Err(e) => {
                    log::warn!(target: "pidroid::review", "telling conversation {}: {e}", note.conversation);
                    continue;
                }
            }
            if let Err(e) = store.drop_note(&note.id) {
                log::error!(target: "pidroid::review", "dropping note {}: {e}", note.id);
            }
        }
    }

    /// Adds a host-side Inbox notice (the awake cap's `AwakePaused`); its id.
    pub(crate) fn add_notice(&self, kind: NoticeKind, detail: Value) -> Result<i64, PolicyError> {
        self.settings.policy.add_notice(kind, detail)
    }

    /// Dismisses Inbox notice `id` (an unknown or dismissed one: nothing happens).
    pub(crate) fn dismiss_notice(&self, id: i64) -> Result<(), PolicyError> {
        self.settings.policy.dismiss_notice(id)
    }

    /// The data directory's root (`db/harness.db`, `policy/policy.db`, `db/surfaces.db` under it).
    pub(crate) fn data_root(&self) -> std::path::PathBuf {
        self.settings.data_dir.root().to_path_buf()
    }

    /// The trusted policy store (F2): sign-in audit rows and the install id are written through
    /// it while the agent runs.
    pub(crate) fn policy(&self) -> &Arc<PolicyStore> {
        &self.settings.policy
    }

    /// The sealed secrets (core-only, like grants). A change applies to egress from its next
    /// hop.
    pub fn secrets(&self) -> AgentSecrets<'_> {
        agent_secrets(&self.settings)
    }

    /// Applies the providers of `reg` (a key saved or removed, a provider saved or deleted, C4):
    /// the agent's custom providers become `reg.customs`, and the model routes and the broker's
    /// list are rebuilt from them and the keys stored now, as every key change rebuilds them.
    /// Credentials are read again from the store (under egress's secrets lock), so a key change
    /// made meanwhile is never undone; keys themselves are written through [`Agent::secrets`].
    /// Then the runtime's providers are replaced (`setProviders` with
    /// [`Registry::boot_providers`] of the registry as it is now). No restart: an in-flight
    /// request's next hop sees the change. A runtime failure is logged, not returned: egress
    /// already enforces the new routes and bindings. The runtime is then marked out of date, and
    /// the current list is sent again before its next use of a provider
    /// ([`Agent::sync_providers`]) or by the next apply.
    pub async fn apply_providers(&self, reg: &Registry) -> Result<(), AgentError> {
        *self
            .settings
            .customs
            .write()
            .unwrap_or_else(|e| e.into_inner()) = reg.customs.clone();
        self.secrets().refresh()?;
        let mut stale = self.settings.providers_stale.lock().await;
        self.send_providers(&mut stale).await
    }

    /// The ids of the providers whose model list can be fetched again (`refreshProviderModels` takes them).
    pub async fn refreshable_providers(&self) -> Result<Vec<String>, AgentError> {
        let ids = self.call("refreshableProviders", json!([])).await?;
        serde_json::from_value(ids)
            .map_err(|e| AgentError::BadResult(format!("refreshableProviders: {e}")))
    }

    /// Fetches provider `provider`'s model list again (`refreshProviderModels`) and returns when the runtime has it.
    /// The runtime is sent the current provider list first if its last `setProviders` failed, so a key saved meanwhile
    /// is known. A failure of the fetch is the runtime's error; the previous list stays.
    pub async fn refresh_models(&self, provider: &str) -> Result<(), AgentError> {
        self.sync_providers().await?;
        self.call("refreshProviderModels", json!([provider]))
            .await
            .map(|_| ())
    }

    /// [`Agent::apply_providers`] of the registry as it is now, after the set of active
    /// extensions changed (turned on, off, or off by a failed load): the extensions' providers
    /// are routed, bound and listed to the runtime as the active versions declare them. A
    /// failure is logged: egress has the new state already or fails closed.
    async fn reapply_providers(&self) {
        let applied = match current_registry(&self.settings) {
            Ok(reg) => self.apply_providers(&reg).await,
            // The registry could not be read: egress is refreshed all the same, and fails closed
            // on the same error, so a turned-off extension keeps no route or key.
            Err(e) => {
                let _ = agent_secrets(&self.settings).refresh();
                Err(e)
            }
        };
        if let Err(e) = applied {
            log::error!(target: "pidroid::agent", "applying providers after an extension change: {e}");
        }
    }

    /// Sends the runtime its provider list again if the last `setProviders` failed (Task 8
    /// review: otherwise a key or provider saved meanwhile would stay unknown to the runtime
    /// until its next boot). Called before input is admitted and before a model is chosen; a
    /// failure is logged and tried again next time.
    async fn sync_providers(&self) -> Result<(), AgentError> {
        let mut stale = self.settings.providers_stale.lock().await;
        if *stale
            || self
                .settings
                .providers_dirty
                .load(std::sync::atomic::Ordering::SeqCst)
        {
            self.send_providers(&mut stale).await?;
        }
        Ok(())
    }

    /// `setProviders` with the current registry's list; `stale` records whether it failed.
    async fn send_providers(&self, stale: &mut bool) -> Result<(), AgentError> {
        // Cleared before the list is read: a change that lands meanwhile sets it again.
        self.settings
            .providers_dirty
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let list = current_registry(&self.settings)?.boot_providers();
        *stale = match self.call("setProviders", json!([list])).await {
            Ok(_) => false,
            Err(e) => {
                log::error!(target: "pidroid::agent", "setProviders: {e}");
                true
            }
        };
        Ok(())
    }

    /// The secret bindings egress applies now, without their values.
    pub(crate) fn secret_bindings(&self) -> Vec<SecretBinding> {
        self.settings.egress_secrets.bindings()
    }

    /// Bumped whenever egress's secret bindings change.
    pub(crate) fn secret_changes(&self) -> watch::Receiver<u64> {
        self.settings.egress_secrets.subscribe()
    }

    /// Test-only: egress applies the stored secrets plus `binding` with `value`, which skips the
    /// store's checks (a name the store refuses, say), until the next change refreshes egress.
    #[cfg(feature = "test-hooks")]
    pub fn debug_put_egress_binding(&self, binding: SecretBinding, value: &str) {
        self.settings
            .egress_secrets
            .replace_with(|| {
                let mut all = self.settings.secrets.bindings_with_values()?;
                all.push((binding, value.to_owned()));
                Ok::<_, SecretError>(all)
            })
            .expect("the stored secrets read");
    }

    /// Test-only: the names of the secrets egress applies now (sealed and ephemeral).
    #[cfg(feature = "test-hooks")]
    pub fn debug_egress_binding_names(&self) -> Vec<String> {
        self.settings
            .egress_secrets
            .bindings()
            .into_iter()
            .map(|b| b.name)
            .collect()
    }

    /// Test-only: how many times the Anytype link's endpoint changes were sent to the runtime
    /// (`mcpChanged`).
    #[cfg(feature = "test-hooks")]
    pub fn debug_anytype_nudges(&self) -> u32 {
        self.settings
            .anytype_hook
            .nudges
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Test-only: the model routes egress applies now.
    #[cfg(feature = "test-hooks")]
    pub fn debug_model_routes(&self) -> Vec<crate::egress::routes::ModelRoute> {
        self.settings.model_routes.current().to_vec()
    }

    /// Test-only: the current runtime's egress resolves `host` with `answers` in turn, then the
    /// last one ([`Egress::debug_set_dns_answers`]: a name that rebinds between lookups).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_set_dns_answers(&self, host: &str, answers: Vec<Vec<std::net::IpAddr>>) {
        if let Some(egress) = &self.parts.read().await.egress {
            egress.debug_set_dns_answers(host, answers);
        }
    }

    /// Test-only: the newest `limit` audit rows, newest first ([`Agent::audit_tail`]), read
    /// while the agent runs (its data directory is locked).
    #[cfg(feature = "test-hooks")]
    pub fn debug_audit_tail(&self, limit: usize) -> Vec<AuditRecord> {
        self.settings.policy.audit_tail(limit).unwrap_or_default()
    }

    /// Test-only: the providers `model:` is allowed for now.
    #[cfg(feature = "test-hooks")]
    pub fn debug_model_providers(&self) -> Vec<String> {
        self.settings.broker.model_providers().to_vec()
    }

    /// The installed extensions (the data directory's one [`ExtensionStore`]).
    pub fn extensions(&self) -> &Arc<ExtensionStore> {
        &self.settings.extensions
    }

    /// The tools of others that loaded extension `name`'s wrappers run around
    /// ([`crate::ext::loader::ExtTools::wraps`]).
    pub fn extension_wraps(&self, name: &str) -> Vec<String> {
        self.settings.ext_tools.wraps(name)
    }

    /// The skills' review record and Settings view ([`crate::skills::Skills`]); its methods
    /// block on file I/O.
    pub fn skills(&self) -> &Arc<crate::skills::Skills> {
        &self.settings.skills
    }

    /// Tells the `skills` built-in that Settings → Skills changed the review record (an
    /// approval, on/off, a delete): it pushes Settings' rows again (`skillsChanged`), so a name
    /// clash whose winner moved shows at once rather than at the next request (plan 2d Task 3
    /// carry). Best effort: a failure is logged, and the next scan or request pushes anyway.
    pub async fn skills_changed(&self) {
        let res = self
            .with_runtime("skillsChanged", |rt| async move {
                rt.call(MODULE, "skillsChanged", Message::json("[]"))
                    .await
                    .map(|_| ())
            })
            .await;
        if let Err(e) = res {
            log::warn!(target: "pidroid::agent", "refreshing Settings' skills: {e}");
        }
    }

    /// Delivers a tap on a notification to the task that posted it (`tap` of `/device/notify`): the
    /// runtime's `deliverNotificationTap` commits the `pidroid.notification-tapped` signal under
    /// `key`. Any app can send the launch intent a tap comes from, so `task_id` and `key` are checked
    /// first ([`crate::device::kinds::check_tap`]), and the runtime treats a finished, unknown or
    /// differently-waiting task as no error. Returns Durable's answer (`delivered`, `closed`,
    /// `not_found`, ...).
    pub async fn notification_tapped(
        &self,
        task_id: &str,
        key: &str,
    ) -> Result<String, AgentError> {
        crate::device::kinds::check_tap(&json!({ "taskId": task_id, "key": key }))
            .map_err(|e| AgentError::BadResult(format!("notification tap: {e}")))?;
        let v = self
            .call("deliverNotificationTap", json!([task_id, key]))
            .await?;
        v.as_str()
            .map(str::to_owned)
            .ok_or_else(|| AgentError::BadResult(format!("deliverNotificationTap: {v}")))
    }

    /// The prompt templates in `/files/prompts` for the composer (plan 2f Task 2): the
    /// `prompt-templates` built-in's cached list (`promptTemplates`), capped and cleaned by
    /// [`crate::templates::cap_templates`] (untrusted display text).
    pub async fn prompt_templates(&self) -> Result<Vec<UiTemplate>, AgentError> {
        let v = self.call("promptTemplates", json!([])).await?;
        crate::templates::cap_templates(&v).map_err(AgentError::BadResult)
    }

    /// Conversation `conversation` as one Markdown file (plan 2f Task 5): the runtime's
    /// `exportMarkdown` (`runtime-js/src/export-md.ts`), exported at `exported_at` (the phone's
    /// local `yyyy-mm-dd hh:mm`, which the caller checked). Returns `(title, markdown)`, both
    /// untrusted text; the caller re-checks the size. A non-decimal id is refused before the
    /// runtime is called; the runtime's own refusals (`NotFound: …`, `LimitExceeded: …`) come
    /// back as its errors.
    pub async fn export_markdown(
        &self,
        conversation: &str,
        exported_at: &str,
    ) -> Result<(String, String), AgentError> {
        check_conversation_id(Some(conversation))?;
        let v = self
            .call("exportMarkdown", json!([conversation, exported_at]))
            .await?;
        let Value::Object(mut v) = v else {
            return Err(AgentError::BadResult(
                "exportMarkdown: not {title, markdown}".into(),
            ));
        };
        match (v.remove("title"), v.remove("markdown")) {
            (Some(Value::String(title)), Some(Value::String(markdown))) => Ok((title, markdown)),
            _ => Err(AgentError::BadResult(
                "exportMarkdown: not {title, markdown}".into(),
            )),
        }
    }

    /// Tells the `mcp-http` built-in that Settings changed the configured MCP servers: it reads
    /// `mcp_config` again, closes and uninstalls the servers removed or changed, and starts the
    /// new ones (`mcpChanged`). Best effort: a failure is logged, and the next runtime reads the
    /// configuration at boot anyway.
    pub async fn mcp_changed(&self) {
        let res = self
            .with_runtime("mcpChanged", |rt| async move {
                rt.call(MODULE, "mcpChanged", Message::json("[]"))
                    .await
                    .map(|_| ())
            })
            .await;
        if let Err(e) = res {
            log::warn!(target: "pidroid::agent", "telling the runtime MCP servers changed: {e}");
        }
    }

    /// Settings' Reconnect: the `mcp-http` built-in connects to server `name` again
    /// (`mcpReconnect`). Best effort, as [`Agent::mcp_changed`].
    pub async fn mcp_reconnect(&self, name: &str) {
        let args = Message::json(json!([name]).to_string());
        let res = self
            .with_runtime("mcpReconnect", |rt| async move {
                rt.call(MODULE, "mcpReconnect", args).await.map(|_| ())
            })
            .await;
        if let Err(e) = res {
            log::warn!(target: "pidroid::agent", "reconnecting an MCP server: {e}");
        }
    }

    /// Dismisses the notices saying a version that was removed again failed to load.
    pub(crate) fn dismiss_failed_notices(&self, name: &str, version: &str) {
        if let Err(e) = self.settings.policy.dismiss_failed_notices(name, version) {
            log::error!(target: "pidroid::agent", "dismissing the notices of {name}: {e}");
        }
    }

    /// Closed once the re-test pass of this start ended.
    pub(crate) fn retests_done(&self) -> watch::Receiver<()> {
        self.retests_done.clone()
    }

    /// What an install of an extension with packages is made with.
    pub(crate) async fn install_deps(&self) -> Result<InstallDeps, AgentError> {
        Ok(InstallDeps {
            env: FetchEnv {
                broker: self.settings.broker.clone(),
                fetch: self.private_fetch().await?,
                converter: self.settings.converter.clone(),
            },
            build: self.build_deps(),
            store: self.extensions().clone(),
            tests: self.extension_tests().clone(),
        })
    }

    /// The packages `version` of `name` has to download before it can be turned on.
    pub(crate) async fn lacking_packages(
        &self,
        name: &str,
        version: &str,
    ) -> Result<Vec<CheckedEntry>, AgentError> {
        let found = self
            .settings
            .extensions
            .all_versions()?
            .into_iter()
            .find(|v| v.name == name && v.version == version);
        Ok(match found {
            Some(v) => lacking_packages(&self.settings, &v).await,
            None => Vec::new(),
        })
    }

    /// What this agent builds extensions with packages with.
    pub(crate) fn build_deps(&self) -> BuildDeps {
        self.settings.builds.clone()
    }

    /// Runs extensions' tests in the sandbox (one run at a time, shared by every caller).
    pub fn extension_tests(&self) -> &Arc<ExtTests> {
        &self.settings.tests
    }

    /// The source change the user is asked about, and its answer.
    pub fn source_proposals(&self) -> &Arc<crate::jsbuild::SourceProposals> {
        &self.settings.source_proposals
    }

    /// Records the user's answer to the source-change card `id` (trusted UI only): Install only after checking that
    /// the installed source is still the one the proposal was made on.
    pub fn answer_source_proposal(
        &self,
        id: &str,
        install: bool,
    ) -> Result<(), crate::jsbuild::proposal::AnswerError> {
        let root = self.settings.data_dir.root().to_path_buf();
        self.settings
            .source_proposals
            .answer(id, install, |staged| {
                crate::jsbuild::proposal::is_current_on_disk(staged, &root)
            })
    }

    /// Drops the waiting source-change card, with a notice, when the installed source is no longer the one it was made
    /// on, so no card stays with a diff against code that does not run.
    pub(crate) fn withdraw_stale_proposal(&self) {
        let root = self.settings.data_dir.root().to_path_buf();
        let withdrawn = self
            .settings
            .source_proposals
            .withdraw_stale(|staged| crate::jsbuild::proposal::is_current_on_disk(staged, &root));
        if withdrawn {
            notice_proposal(
                &self.settings.policy,
                NoticeKind::SourceProposalDropped,
                crate::jsbuild::proposal_recovery::CHANGED,
            );
        }
    }

    /// Returns once no turn is running (a turn that waits only on the user has ended: it returned parked).
    pub async fn when_idle(&self) {
        let mut turns = self.turns.subscribe();
        let _ = turns.wait_for(|t| t.is_empty()).await;
    }

    /// Makes generation `id` of PiDroid's own code the active one (`None`: the original code alone, and the
    /// rollback of every edit) and restarts the runtime onto it once no turn is running (trusted UI only). Returns
    /// after the restart. A generation that is gone or parked changes nothing; one that will not start is parked and
    /// the code that ran before runs again ([`crate::jsbuild::InstallError::StartFailed`]).
    pub async fn set_js_generation(
        &self,
        id: Option<u64>,
    ) -> Result<(), crate::jsbuild::InstallError> {
        crate::jsbuild::set_generation(&self.install_env(), id).await
    }

    /// What a switch needs, owning everything it holds: a caller drops its guard on the agent, then waits.
    pub fn install_env(&self) -> crate::jsbuild::InstallEnv {
        AgentHost {
            settings: self.settings.clone(),
            parts: self.parts.clone(),
            turns: self.turns.clone(),
        }
        .env()
    }

    /// Bumped by every change of the installed versions or the pending proposals.
    pub(crate) fn extension_changes(&self) -> watch::Receiver<u64> {
        self.settings.extensions.subscribe()
    }

    /// Hot load (trusted UI only: an install answer, a rollback or an enable): verifies
    /// installed version `version` of `name`, loads its `install:<name>@<version>` module into
    /// the running runtime and calls its `install` (which replaces the name's installed version
    /// in place, upstream `Registry.install`); only then makes it the name's active version. On
    /// failure the previous active version stays installed in the registry and active: the
    /// new one gets the load error and an `ExtensionFailed` notice, and a limit trip while it
    /// loads is blamed on it ([`note_trip`]) as the runtime restarts.
    ///
    /// A version tested against other bundled packages (an old one, rolled back to) runs its
    /// tests in the sandbox first ([`retest`], spec §7.7): when they fail it is refused the same
    /// way (`<name> <version>: its tests failed: …`); when they could not run it is refused
    /// with no load error; when they pass its stamp is recorded, then it loads.
    ///
    /// Either way the `skills` built-in then pushes Settings' rows again
    /// ([`Agent::skills_changed`]): which version is active decides which extension skills are
    /// listed (plan 2d Task 7).
    pub async fn activate(&self, name: &str, version: &str) -> Result<(), AgentError> {
        let out = self.activate_now(name, version).await;
        self.activated().await;
        out
    }

    /// Holds off activating, turning off and deleting versions while it is held: for an install, which looks at what
    /// is installed and then changes it ([`Agent::activate_held`]).
    pub(crate) async fn hold_versions(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.settings.activation.lock().await
    }

    /// [`Agent::activate`] under `_held`, without what follows a change of the active versions: the caller runs
    /// [`Agent::activated`] once it has let go.
    pub(crate) async fn activate_held(
        &self,
        _held: &tokio::sync::MutexGuard<'_, ()>,
        name: &str,
        version: &str,
    ) -> Result<(), AgentError> {
        self.activate_locked(name, version).await
    }

    /// What follows a change of the active versions.
    pub(crate) async fn activated(&self) {
        self.reapply_providers().await;
        self.skills_changed().await;
    }

    /// [`Agent::activate`] without the skills push.
    async fn activate_now(&self, name: &str, version: &str) -> Result<(), AgentError> {
        let _one = self.settings.activation.lock().await;
        self.activate_locked(name, version).await
    }

    /// [`Agent::activate_now`], the caller holding the `activation` lock.
    async fn activate_locked(&self, name: &str, version: &str) -> Result<(), AgentError> {
        if let AgentState::Terminal(reason) = self.settings.diag.settled().await {
            return Err(AgentError::Terminal(reason));
        }
        let v = self
            .settings
            .extensions
            .all_versions()?
            .into_iter()
            .find(|v| v.name == name && v.version == version)
            .ok_or_else(|| ExtError::NotFound(format!("version {version} of {name}")))?;
        if crate::ext::is_reserved_name(name) {
            return Err(AgentError::Extension(ExtError::Invalid(format!(
                "{name} {version}: {}",
                name_taken(name)
            ))));
        }
        // An id another extension (or a built-in) declares cannot be served twice.
        if let Err(clash) = crate::providers::extension::check_provider_clash(
            &self.settings.extensions,
            &v.name,
            &v.manifest.providers,
        ) {
            return Err(AgentError::Extension(ExtError::Invalid(format!(
                "{name} {version}: {clash}"
            ))));
        }
        // Nor can one secret name stand for two destinations.
        if let Err(clash) = crate::ext::secrets::check_secret_clash(
            &self.settings.extensions,
            &v.name,
            &v.manifest.secrets,
        ) {
            return Err(AgentError::Extension(ExtError::Invalid(format!(
                "{name} {version}: {clash}"
            ))));
        }
        // Turned on again by the user: a version turned off earlier loads again.
        self.settings
            .turned_off
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(v.name.clone(), v.version.clone()));
        let failed = |reason: &str| {
            AgentError::Extension(ExtError::Invalid(format!("{name} {version}: {reason}")))
        };
        // An old version, tested against other bundled packages: its tests run again first.
        if is_stale(&self.settings, &v) {
            let build = match retest(&self.settings, &v, "its tests failed").await {
                Ok(build) => build,
                Err(not) => {
                    return Err(match not {
                        NotPassed::Failed(reason) => {
                            if v.active {
                                turn_off(&self.settings, &v, &reason);
                                abort_outdated_runs(&self.settings, &*self.parts.read().await)
                                    .await;
                            } else {
                                record_failure(&self.settings, &v, &reason);
                            }
                            failed(&reason)
                        }
                        NotPassed::Unavailable(reason) => {
                            failed(&format!("its tests could not run right now ({reason})"))
                        }
                    })
                }
            };
            record_passed(&self.settings, &v, build)?;
        }
        // This runtime holds the modules of other files under the same name: a new one first.
        let outdated = {
            let parts = self.parts.read().await;
            parts
                .modules
                .inner()
                .holds_other(&v.name, &v.version, &v.digest)
                .then_some(parts.generation)
        };
        if let Some(generation) = outdated {
            restart(
                self.parts.clone(),
                self.settings.clone(),
                generation,
                "activateExtension",
            )
            .await?;
        }
        // Held until the version is active, so a restart cannot rebuild the runtime in between
        // (it would load the old active version).
        let parts = self.parts.read().await;
        let loaded = hot_load(&self.settings, &self.parts, parts, &v, true).await;
        let parts = self.parts.read().await;
        // Runs of the version replaced (or of one the load turned off) end: a rerun must not
        // replay answers into changed code.
        abort_outdated_runs(&self.settings, &parts).await;
        loaded?;
        // An answer stored while it was not loaded can be delivered.
        deliver_dialogs(
            &self.settings,
            &parts,
            &deliverable_dialogs(&self.settings),
            false,
        )
        .await;
        // Its tasks that were blocked can run again.
        refresh_blocked_notice(&self.settings, &parts).await;
        Ok(())
    }

    /// Turns `name` off (trusted UI only): no version is active, and the runtime uninstalls it
    /// (upstream `Registry.uninstall`), so its tools are gone from the next request on; a call
    /// of one in an old conversation gets the Harness's `unavailable` error result. Holds the
    /// parts while it changes the store, the loaded set and that runtime, so no rebuild loads
    /// it in between; when the runtime cannot uninstall it, the runtime is rebuilt (loading
    /// only the active versions) rather than left offering its tools. Tasks of its own kinds
    /// are then blocked: the `TasksBlocked` notice offers to stop them
    /// ([`refresh_blocked_notice`]).
    ///
    /// The `skills` built-in then pushes Settings' rows again, without the extension's skills.
    pub async fn deactivate(&self, name: &str) -> Result<(), AgentError> {
        let out = self.deactivate_now(name).await;
        self.reapply_providers().await;
        self.skills_changed().await;
        out
    }

    /// Deletes `version` of extension `name`, or with `None` every version. Deleting the active
    /// version turns the extension off; nothing else is turned on. Deleting the whole extension
    /// (or its last version) also forgets the reviews of its skills. Trusted UI only.
    pub async fn delete_extension(
        &self,
        name: &str,
        version: Option<&str>,
    ) -> Result<(), AgentError> {
        let out = self.delete_extension_now(name, version).await;
        self.reapply_providers().await;
        self.skills_changed().await;
        out
    }

    /// [`Agent::delete_extension`] without the skills push.
    async fn delete_extension_now(
        &self,
        name: &str,
        version: Option<&str>,
    ) -> Result<(), AgentError> {
        let _one = self.settings.activation.lock().await;
        if let AgentState::Terminal(reason) = self.settings.diag.settled().await {
            return Err(AgentError::Terminal(reason));
        }
        let (going, staying): (Vec<_>, Vec<_>) = self
            .settings
            .extensions
            .all_versions()?
            .into_iter()
            .filter(|v| v.name == name)
            .partition(|v| version.is_none_or(|x| v.version == x));
        if going.iter().any(|v| v.active) {
            self.turn_off(name).await?;
        }
        // Before the rows go: a delete that stops here can be tried again.
        if staying.is_empty() {
            self.forget_permissions(name).await?;
            self.settings.skills.forget_extension(name).map_err(|e| {
                AgentError::Extension(ExtError::Invalid(format!(
                    "{name} was not deleted: the reviews of its skills could not be removed: {e}"
                )))
            })?;
        }
        self.settings.extensions.delete(name, version)?;
        if staying.is_empty() {
            dismiss_old_style_notices(&self.settings, name);
        }
        {
            let mut off = self
                .settings
                .turned_off
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for v in &going {
                off.remove(&(v.name.clone(), v.version.clone()));
            }
        }
        Ok(())
    }

    /// Denies the cards waiting for a permission of extension `name`'s own, then removes every
    /// permission it has, so that nothing of it reaches an extension installed under the name
    /// later. The caller holds the `activation` lock and has turned `name` off.
    async fn forget_permissions(&self, name: &str) -> Result<(), AgentError> {
        let failed = |e: &dyn std::fmt::Display| {
            AgentError::Extension(ExtError::Invalid(format!(
                "{name} was not deleted: its permissions could not be removed: {e}"
            )))
        };
        let approvals = self.approvals();
        // A call still in flight must not file a card after the ones below are listed.
        self.settings.broker.forgetting_extension();
        let waiting = || -> Result<Vec<ApprovalId>, AgentError> {
            Ok(approvals
                .pending()
                .map_err(|e| failed(&e))?
                .into_iter()
                .filter(|p| p.request.path().ext_owner() == Some(name))
                .map(|p| p.id)
                .collect())
        };
        for id in waiting()? {
            let denied = approvals
                .answer(&id, ApprovalAnswer::Deny(GrantScope::Once))
                .await;
            // A card the user answered meanwhile is no longer waiting.
            if let Err(e) = denied {
                if waiting()?.contains(&id) {
                    return Err(failed(&e));
                }
            }
        }
        // After the denials, which leave grants of their own.
        self.grants().revoke_extension(name).map_err(|e| failed(&e))
    }

    /// [`Agent::deactivate`] without the skills push.
    async fn deactivate_now(&self, name: &str) -> Result<(), AgentError> {
        let _one = self.settings.activation.lock().await;
        if let AgentState::Terminal(reason) = self.settings.diag.settled().await {
            return Err(AgentError::Terminal(reason));
        }
        self.turn_off(name).await
    }

    /// Turns `name` off and takes it out of the runtime; the caller holds the `activation` lock.
    async fn turn_off(&self, name: &str) -> Result<(), AgentError> {
        let parts = self.parts.read().await;
        let generation = parts.generation;
        self.settings.extensions.set_active(name, None)?;
        self.settings.known.remove(name);
        self.settings.ext_tools.release(name);
        clear_slots(&self.settings, name);
        // Its runs end with it, and so do the dialogs they show.
        abort_outdated_runs(&self.settings, &parts).await;
        let args = Message::json(json!([name]).to_string());
        match parts.rt.call(MODULE, "uninstallExtension", args).await {
            Ok(_) => {}
            // Not loaded in this runtime (turned off, or skipped): nothing to remove.
            Err(RuntimeError::Js(e)) if e.contains("is not an installed extension") => {}
            Err(e) => {
                log::warn!(target: "pidroid::agent", "uninstalling {name}: {e}; rebuilding the runtime");
                drop(parts);
                return restart(
                    self.parts.clone(),
                    self.settings.clone(),
                    generation,
                    "uninstallExtension",
                )
                .await;
            }
        }
        // Its own task kinds have no definition now.
        refresh_blocked_notice(&self.settings, &parts).await;
        Ok(())
    }

    /// **Stop them** on `TasksBlocked` notice `notice_id` (trusted UI only): aborts every task
    /// blocked on a missing definition with upstream `Harness.abortTask` (runtime
    /// `abortBlockedTasks`), which settles each as `orphaned`, so the conversations waiting on
    /// them can go on, then dismisses the notice. Holds [`Settings::activation`] throughout, so
    /// no extension is turned on or off in between. Refused (`Invalid`, nothing aborted) while
    /// an extension that is on is not loaded ([`all_active_loaded`]: waiting for its re-test,
    /// not loaded this time, or extensions skipped): its tasks lack a definition only for now.
    /// Returns how many it stopped.
    pub async fn stop_blocked_tasks(&self, notice_id: i64) -> Result<u32, AgentError> {
        let _one = self.settings.activation.lock().await;
        if let AgentState::Terminal(reason) = self.settings.diag.settled().await {
            return Err(AgentError::Terminal(reason));
        }
        // Held for the check and the call, so no restart (which takes no `activation`) can
        // rebuild the runtime in between and leave an extension that is on unloaded. Not
        // through `with_runtime`, which takes the parts itself.
        let parts = self.parts.read().await;
        if !all_active_loaded(&self.settings) {
            return Err(ExtError::Invalid(STILL_LOADING.into()).into());
        }
        let out = parts
            .rt
            .call(MODULE, "abortBlockedTasks", Message::json("[]"))
            .await
            .and_then(json_result)?;
        drop(parts);
        let n = serde_json::from_str::<u32>(&out)
            .map_err(|e| AgentError::BadResult(format!("abortBlockedTasks: {e}: {out}")))?;
        self.settings.policy.dismiss_notice(notice_id)?;
        Ok(n)
    }

    /// Home's pinned surfaces (core-only: the runtime cannot open `surfaces.db`).
    pub fn surfaces(&self) -> &SurfaceStore {
        &self.settings.surfaces
    }

    /// Submits user input to conversation `conversation` (default: the one shown; idempotent per
    /// `request_id` there) and waits until it is answered or that conversation parks (see
    /// [`SubmitOutcome::Parked`]). The admission and the list's title and update time are one
    /// commit. An unlisted conversation is a runtime `NotFound: …` error.
    pub async fn submit(
        &self,
        text: &str,
        request_id: &str,
        conversation: Option<&str>,
    ) -> Result<SubmitOutcome, AgentError> {
        self.submit_with(text, request_id, conversation, &[]).await
    }

    /// [`Agent::submit`] with `attachments`: VFS paths under `/inbox` the runtime turns into
    /// image blocks (fitted by `image_prepare`) or path lines (plan 1d Task 11). The caller
    /// checks them ([`crate::app::App::submit_text`]); the runtime reads them through the VFS.
    pub async fn submit_with(
        &self,
        text: &str,
        request_id: &str,
        conversation: Option<&str>,
        attachments: &[String],
    ) -> Result<SubmitOutcome, AgentError> {
        self.submit_input(text, request_id, conversation, attachments, None, None)
            .await
    }

    /// [`Agent::submit_with`] with `skill`, a skill chosen in the composer (plan 2d Task 4,
    /// owner answer 6), and `template`, a prompt template picked there (plan 2f Task 2).
    ///
    /// A skill is refused first unless it is on now
    /// ([`crate::skills::Skills::check_invocable`]: a built-in, or a user skill approved with
    /// its current files and on; [`crate::skills::SkillsError::NotOn`] or
    /// [`crate::skills::SkillsError::InvokeTooLarge`]); a template name that is no template name
    /// ([`crate::templates::is_template_name`]) is refused before any runtime call with
    /// [`crate::templates::TemplatesError::NotFound`]. The runtime then reads the template now
    /// and expands it with `text` (its own `NotFound: no prompt named <name>` and `LimitExceeded:
    /// the prompt expands to …` become [`AgentError::Templates`]), and admits upstream's skill
    /// block, built from the `SKILL.md` text Rust hashed, followed by the expansion (or `text`).
    pub async fn submit_input(
        &self,
        text: &str,
        request_id: &str,
        conversation: Option<&str>,
        attachments: &[String],
        skill: Option<&str>,
        template: Option<&str>,
    ) -> Result<SubmitOutcome, AgentError> {
        self.submit_reporting(
            text,
            request_id,
            conversation,
            attachments,
            skill,
            template,
            None,
        )
        .await
    }

    /// [`Agent::submit_input`], polling `admitted` once the input is stored, before waiting for its outcome.
    #[allow(clippy::too_many_arguments)]
    pub async fn submit_reporting(
        &self,
        text: &str,
        request_id: &str,
        conversation: Option<&str>,
        attachments: &[String],
        skill: Option<&str>,
        template: Option<&str>,
        admitted: Option<Admitted<'_>>,
    ) -> Result<SubmitOutcome, AgentError> {
        check_conversation_id(conversation)?;
        if let Some(name) = template {
            if !crate::templates::is_template_name(name) {
                return Err(crate::templates::TemplatesError::NotFound(name.to_owned()).into());
            }
        }
        if let Some(name) = skill {
            let skills = self.settings.skills.clone();
            let name = name.to_owned();
            tokio::task::spawn_blocking(move || skills.check_invocable(&name))
                .await
                .map_err(|e| AgentError::BadResult(format!("checking the skill: {e}")))??;
        }
        self.admit_model(conversation).await?;
        let _turn = self.turn(conversation);
        let stored = self
            .call(
                "admitSend",
                json!([text, request_id, conversation, attachments, skill, template]),
            )
            .await
            .map_err(|e| match e {
                AgentError::Runtime(RuntimeError::Js(m)) => {
                    if let Some(text) = waiting_refusal(&m) {
                        return AgentError::CannotWait(text);
                    }
                    match crate::templates::runtime_refusal(&m, template) {
                        Some(refusal) => refusal.into(),
                        None => AgentError::Runtime(RuntimeError::Js(m)),
                    }
                }
                e => e,
            })?;
        if let Some(admitted) = admitted {
            admitted.await;
        }
        let v = self.call("awaitSend", json!([stored])).await?;
        match v["status"].as_str() {
            Some("answered") => Ok(SubmitOutcome::Answered),
            Some("parked") => Ok(SubmitOutcome::Parked),
            Some("withdrawn") => Ok(SubmitOutcome::Withdrawn),
            _ => Err(AgentError::BadResult(format!("awaitSend: {v}"))),
        }
    }

    /// Take back: withdraws waiting send `send` of conversation `conversation`; `false` when it has already reached the
    /// transcript.
    pub async fn take_back(&self, conversation: &str, send: &str) -> Result<bool, AgentError> {
        check_conversation_id(Some(conversation))?;
        let v = self.call("takeBack", json!([conversation, send])).await?;
        v.as_bool()
            .ok_or_else(|| AgentError::BadResult(format!("takeBack: {v}")))
    }

    /// The withdrawn sends of conversation `conversation` in send order, as the runtime reports them.
    pub(crate) async fn withdrawn_sends(&self, conversation: &str) -> Result<Value, AgentError> {
        check_conversation_id(Some(conversation))?;
        self.call("withdrawnSends", json!([conversation])).await
    }

    /// Has the runtime forget sends the composer's draft now holds.
    pub(crate) async fn forget_withdrawn(
        &self,
        conversation: &str,
        sends: &[String],
    ) -> Result<(), AgentError> {
        check_conversation_id(Some(conversation))?;
        self.call("forgetWithdrawn", json!([conversation, sends]))
            .await
            .map(drop)
    }

    /// Submits renderer message `message` (an A2UI v1.0 `ActionMessage` or `ErrorMessage`,
    /// checked by [`crate::app::App::submit_ui_message`]) from surface `surface_key` to
    /// conversation `conversation` (default: the one shown) as a turn, upstream's renderer→agent path
    /// framed as data (plan 1d Task 16), and waits like [`Agent::submit`].
    /// An error names `render_id`, the entry id of the `render_ui` result that drew the surface.
    /// [`SubmitOutcome::Dropped`]: the runtime made no turn of it (a message upstream's
    /// processor refuses or answers itself; an error from a stale render, from a render that
    /// already reported, or past the error-turn cap).
    pub async fn submit_ui_message(
        &self,
        conversation: Option<&str>,
        surface_key: &str,
        message: &Value,
        request_id: &str,
        render_id: Option<&str>,
    ) -> Result<SubmitOutcome, AgentError> {
        check_conversation_id(conversation)?;
        self.admit_model(conversation).await?;
        let _turn = self.turn(conversation);
        let v = self
            .call(
                "submitUiMessage",
                json!([conversation, surface_key, message, request_id, render_id]),
            )
            .await?;
        match v["status"].as_str() {
            Some("answered") => Ok(SubmitOutcome::Answered),
            Some("parked") => Ok(SubmitOutcome::Parked),
            Some("dropped") => Ok(SubmitOutcome::Dropped),
            _ => Err(AgentError::BadResult(format!("submitUiMessage: {v}"))),
        }
    }

    /// Starts a run of an extension handler in conversation `conversation` (spec §5.6, "One
    /// runner task"): records the run's route ([`crate::ui_runs::RunRoutes::route`]) and calls
    /// the runtime's `runExtension`, which creates the `pidroid.ext-run` task and returns its id
    /// at once, without waiting for the handler. The task's first gate presents the route's
    /// token, which binds the run's lease to `run:<ext>/action` or `run:<ext>/<command>`. The
    /// run's input records the extension's version: its active installed version, or `builtin`
    /// for a built-in. An extension that is neither is [`ExtError::NotFound`].
    pub async fn run_extension(
        &self,
        conversation: &str,
        request: RunRequest,
    ) -> Result<RunStarted, AgentError> {
        check_conversation_id(Some(conversation))?;
        let version = self.run_version(request.ext())?;
        let runs = self.broker().runs();
        let record = RunRecord {
            ext: request.ext().to_owned(),
            version: version.clone(),
            tool: request.pseudo_tool(),
            conversation: conversation.to_owned(),
            // Every conversation is its own thread root (`threadOf`, runtime-js/src/approvals.ts).
            thread: conversation.to_owned(),
        };
        let token = runs
            .route(record, self.settings.clock.now_ms())
            .map_err(AgentError::BadResult)?;
        let v = match self
            .call(
                "runExtension",
                json!([conversation, request.to_wire(&version), token]),
            )
            .await
        {
            Ok(v) => v,
            Err(e) => {
                runs.forget_route(&token);
                return Err(e);
            }
        };
        match v["taskId"].as_str() {
            Some(id) if !id.is_empty() => Ok(RunStarted {
                task_id: id.to_owned(),
            }),
            _ => Err(AgentError::BadResult(format!("runExtension: {v}"))),
        }
    }

    /// The version an extension run records for `ext` ([`current_run_version`]): the build's key
    /// for a built-in, else its active installed version.
    fn run_version(&self, ext: &str) -> Result<String, AgentError> {
        current_run_version(&self.settings, ext)?
            .ok_or_else(|| ExtError::NotFound(format!("extension {ext}")).into())
    }

    /// Takes the user's answer to dialog `n` of extension run or tool call `run_id` (spec §5.6): `answer` is the
    /// tapped component's action (its `name` and `context` go to the handler; its `sourceComponentId` has to name a button of
    /// the dialog and is kept with it), `None` a dismissal. Only the dialog its conversation shows takes one
    /// ([`crate::ui_runs::RunRoutes::answer_input`]); any other is `Ok(false)` and nothing is
    /// sent. The answer is stored first, then the runtime signals the run's task ([`end_dialog`]), which wakes and
    /// reruns its handler. A runtime that says it did not take the answer leaves the dialog waiting again, with its
    /// error. One that died before it said so leaves the answer stored: the next runtime is given it
    /// ([`deliver_dialogs`]), and Durable takes it once.
    pub async fn answer_custom_input(
        &self,
        run_id: &str,
        n: u32,
        answer: Option<&Value>,
    ) -> Result<bool, AgentError> {
        let runs = self.broker().runs();
        if !runs.is_shown(run_id, n)? {
            return Ok(false);
        }
        // An installed extension that is not loaded yet (after an app update it waits for its
        // re-test) cannot take the answer: woken without its code, the call would fail and the
        // answer be lost. A dismissal loses nothing.
        if let Some(ext) = runs.ext_of(run_id)? {
            if answer.is_some() && !is_loaded(&self.settings, &ext) {
                return Err(ExtError::Invalid(format!(
                    "{ext} isn't loaded yet. Try again in a moment."
                ))
                .into());
            }
        }
        if let Some(answer) = answer {
            let button = answer["sourceComponentId"].as_str().unwrap_or_default();
            if !runs.has_button(run_id, n, button)? {
                return Err(
                    ExtError::Invalid("That button isn't part of the question.".into()).into(),
                );
            }
        }
        let at_ms = self.broker().clock().now_ms();
        let zone = self.broker().clock().zone();
        if runs.answer_input(run_id, n, answer, at_ms, &zone)?.is_err() {
            return Ok(false);
        }
        let at_ms = i64::try_from(at_ms).unwrap_or(i64::MAX);
        let end = DialogEnd::of(answer.cloned(), at_ms, zone);
        let told = end_dialog(self.broker(), run_id, n, &end, false, |args| {
            self.call("answerRun", args)
        })
        .await;
        match told {
            Ok(()) => Ok(true),
            Err(e @ (AgentError::Runtime(RuntimeError::Js(_)) | AgentError::BadResult(_))) => {
                runs.reopen_input(run_id, n)?;
                Err(e)
            }
            Err(e) => {
                log::warn!(target: "pidroid::agent", "the answer to dialog {n} of {run_id} waits for the next runtime: {e}");
                // The answer is kept, so the dialog leaves the screen.
                runs.inputs_changed();
                Ok(true)
            }
        }
    }

    /// Retries conversation `conversation`'s failed run (`pi.live.runFailure`) with a Durable
    /// `continue` under `request_id`, which also places the inputs queued behind it, and waits like
    /// [`Agent::submit`]. Runtime errors: `Busy: …` while a run works, `Nothing to retry` without a
    /// failure, `NotFound: …` for an unlisted conversation.
    pub async fn retry_conversation(
        &self,
        conversation: &str,
        request_id: &str,
    ) -> Result<SubmitOutcome, AgentError> {
        check_conversation_id(Some(conversation))?;
        self.admit_model(Some(conversation)).await?;
        let _turn = self.turn(Some(conversation));
        let v = self
            .call("retryConversation", json!([conversation, request_id]))
            .await?;
        match v["status"].as_str() {
            Some("answered") => Ok(SubmitOutcome::Answered),
            Some("parked") => Ok(SubmitOutcome::Parked),
            _ => Err(AgentError::BadResult(format!("retryConversation: {v}"))),
        }
    }

    /// A turn of `conversation` running until the guard drops ([`Agent::stop_turn`]).
    fn turn(&self, conversation: Option<&str>) -> TurnGuard<'_> {
        let key = conversation.unwrap_or_default().to_owned();
        self.turns
            .send_modify(|t| *t.entry(key.clone()).or_default() += 1);
        TurnGuard { agent: self, key }
    }

    /// Stop (Phase 4b carry a): asks the runtime to abort conversation `conversation`'s work
    /// (`stopConversation`), its extension runs included (their records and dialogs end at
    /// once, spec §5.6), and if its turn (a `submit`, `submitUiMessage` or
    /// `retryConversation` running here) has not ended within [`STOP_GRACE`], discards the
    /// runtime as after a crash: its child is killed first, the turn fails
    /// [`AgentError::RuntimeRestarted`], and the next call gets a fresh runtime, which aborts
    /// the conversation's work before anything else calls it ([`Settings::stopped`]), so
    /// Durable does not resume the stopped run there. So a stop does not rest on the runtime's
    /// cooperation. `NotFound: …` for a conversation that is not
    /// listed. [`StopOutcome::Discarded`] when the runtime was discarded.
    pub async fn stop_turn(&self, conversation: &str) -> Result<StopOutcome, AgentError> {
        check_conversation_id(Some(conversation))?;
        let generation = self.parts.read().await.generation;
        let mut turns = self.turns.subscribe();
        // The conversation's extension runs end too, and the dialogs they and its tool calls
        // show go at once.
        let stored: Vec<StoredRun> = self
            .broker()
            .runs()
            .stored_runs()?
            .into_iter()
            .filter(|r| r.conversation == conversation)
            .collect();
        for run in &stored {
            self.broker().cancel_task(&run.task_id)?;
        }
        let runs: Vec<String> = stored
            .into_iter()
            .filter(|r| r.kind == CallKind::Run)
            .map(|r| r.task_id)
            .collect();
        let ended = async {
            // The runtime refused the stop itself (an unknown conversation): nothing to end.
            // Otherwise it answered, or died meanwhile (which ends the turn too).
            if let Err(e @ AgentError::Runtime(RuntimeError::Js(_))) =
                self.call("stopConversation", json!([conversation])).await
            {
                return Err(e);
            }
            // The conversation's abort reaches its runs; aborted by id as well, so none waits on.
            if !runs.is_empty() {
                if let Err(e) = self.call("abortRuns", json!([runs])).await {
                    log::warn!(target: "pidroid::agent", "aborting the stopped conversation's runs: {e}");
                }
            }
            let _ = turns
                .wait_for(|t| t.get(conversation).copied().unwrap_or(0) == 0)
                .await;
            Ok(())
        };
        match tokio::time::timeout(STOP_GRACE, ended).await {
            Ok(res) => res.map(|()| StopOutcome::Stopped),
            Err(_) => {
                log::warn!(target: "pidroid::agent", "a stop did not end the turn within {STOP_GRACE:?}; discarding the runtime");
                // Killed first, as in a crash: the restart's bounded close then asks nothing of
                // the runtime that ignored the stop.
                // Recorded before the kill, under the read lock (so for the generation still
                // running): the kill fails the turn at once, and its own restart may replace this
                // generation before ours; whichever does aborts the conversation's work. A
                // generation already replaced records nothing.
                let rt = {
                    let p = self.parts.read().await;
                    (p.generation == generation).then(|| {
                        self.settings
                            .stopped
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push((generation, conversation.to_owned()));
                        p.rt.clone()
                    })
                };
                if let Some(rt) = rt {
                    let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, rt.shutdown()).await;
                }
                #[cfg(feature = "test-hooks")]
                {
                    let delay = *self.stop_restart_delay.lock().unwrap();
                    if let Some(delay) = delay {
                        tokio::time::sleep(delay).await;
                    }
                }
                restart(
                    self.parts.clone(),
                    self.settings.clone(),
                    generation,
                    "stop",
                )
                .await?;
                Ok(StopOutcome::Discarded)
            }
        }
    }

    /// Resumes scheduling and waits until nothing can run: the harness is idle, or every
    /// task left waits for a signal or a sleep more than 2 minutes away, or only on the user
    /// (a host call waiting on a card, or a script awaiting parked calls: plan 2c Task 7), which
    /// returns [`WakeState::waiting_on_user`].
    pub async fn resume(&self) -> Result<WakeState, AgentError> {
        #[cfg(feature = "test-hooks")]
        {
            let gate = self.hold_resume.lock().unwrap().clone();
            if let Some(gate) = gate {
                gate.notified().await;
            }
        }
        let v = self.call("resume", json!([])).await?;
        let wake =
            WakeState::from_js(&v).ok_or_else(|| AgentError::BadResult(format!("resume: {v}")))?;
        self.settings.wake.send_replace(wake);
        Ok(wake)
    }

    /// The wake as the runtime evaluates it now, after every evaluation already queued (an
    /// answer's delivery queues one), published like a `wake_changed` report. [`crate::app`]
    /// reads it before closing an agent that waits on the user (plan 2c Task 11 fix round 1).
    pub async fn wake_report(&self) -> Result<WakeState, AgentError> {
        let v = self.call("wakeReport", json!([])).await?;
        let wake = WakeState::from_js(&v)
            .ok_or_else(|| AgentError::BadResult(format!("wakeReport: {v}")))?;
        self.settings.wake.send_replace(wake);
        Ok(wake)
    }

    /// A new ownerless conversation on `agent`, else on the stored default ([`Agent::default_agent`],
    /// read on each call), in a folder of its own, listed at once (it is not selected);
    /// its id. Refused, creating nothing ([`AgentError::ModelUnavailable`], spec "No
    /// silent fallback"): with neither, [`UnavailableReason::NoDefault`] (nothing is guessed,
    /// C5); a provider that is gone or not usable (checks 1–2; `default` when it is the stored
    /// default's). A model pi-ai does not list is a runtime `ModelUnavailable: <id>` error
    /// (check 3). `agent` is not stored as the default.
    pub async fn create_conversation(
        &self,
        agent: Option<&AgentChoice>,
    ) -> Result<String, AgentError> {
        self.create_conversation_in(agent, None).await
    }

    /// [`Agent::create_conversation`] with `folder` as the conversation's working directory
    /// (its agent `cwd`; `None`: one of its own, `runtime-js/src/conversation-folder.ts`).
    /// `folder` must have passed [`check_folder`](crate::vfs::path::check_folder); a path that is
    /// not a folder is a runtime `invalid: …` error.
    pub async fn create_conversation_in(
        &self,
        agent: Option<&AgentChoice>,
        folder: Option<&str>,
    ) -> Result<String, AgentError> {
        let default = agent.is_none();
        let choice = match agent {
            Some(c) => checked(&c.provider, &c.model_id, &c.thinking_level)?,
            None => self.default_agent().ok_or(AgentError::ModelUnavailable {
                model_id: String::new(),
                default: true,
                reason: UnavailableReason::NoDefault,
            })?,
        };
        provider_check(&current_registry(&self.settings)?, &choice.provider).map_err(|reason| {
            AgentError::ModelUnavailable {
                model_id: choice.model_id.clone(),
                default,
                reason,
            }
        })?;
        self.sync_providers().await?;
        let v = self
            .call("createConversation", json!([choice, folder]))
            .await?;
        match v.as_str() {
            Some(id) if valid_conversation_id(id) => Ok(id.to_owned()),
            _ => Err(AgentError::BadResult(format!("createConversation: {v}"))),
        }
    }

    /// pi-ai's chat models of every provider the runtime has, with their thinking levels,
    /// checked, capped and cleaned ([`crate::models::parse_models`]: models of a provider that
    /// is no shipped built-in or saved custom provider are dropped).
    pub async fn models(&self) -> Result<Vec<ModelInfo>, AgentError> {
        self.sync_providers().await?;
        let v = self.call("models", json!([])).await?;
        parse_models(&v, &current_registry(&self.settings)?)
            .ok_or_else(|| AgentError::BadResult(format!("models: {v}")))
    }

    /// The [`Registry`] as it is now: the saved custom providers and the stored credentials.
    pub fn registry(&self) -> Result<Registry, AgentError> {
        current_registry(&self.settings)
    }

    /// Listed conversation `id`'s provider, model and level as the runtime reports them (Durable's
    /// `pi.agent`, plan 2g Decision 4); `None` while it has no model. Untrusted (C19): Rust uses it
    /// only to choose a refusal. An unlisted conversation is a runtime `NotFound: …` error.
    pub async fn conversation_agent(&self, id: &str) -> Result<Option<AgentChoice>, AgentError> {
        check_conversation_id(Some(id))?;
        let v = self.call("conversationAgent", json!([id])).await?;
        if v.is_null() {
            return Ok(None);
        }
        serde_json::from_value::<AgentChoice>(v.clone())
            .map(Some)
            .map_err(|_| AgentError::BadResult(format!("conversationAgent: {v}")))
    }

    /// Checks 0–2 of the no-fallback order (spec "No silent fallback") before input to
    /// `conversation` (default: the one shown) is admitted: a model is chosen, else
    /// [`UnavailableReason::NoDefault`]; its provider is known and usable ([`provider_check`]).
    /// The runtime's `checkModel` runs check 3 as it admits the input. With no conversation
    /// shown, the runtime's own refusal stands.
    async fn admit_model(&self, conversation: Option<&str>) -> Result<(), AgentError> {
        self.sync_providers().await?;
        let Some(id) = conversation
            .map(str::to_owned)
            .or_else(|| self.selected_conversation())
        else {
            return Ok(());
        };
        let refused = |model_id: String, reason| AgentError::ModelUnavailable {
            model_id,
            default: false,
            reason,
        };
        match self.conversation_agent(&id).await? {
            None => Err(refused(String::new(), UnavailableReason::NoDefault)),
            // The id is the runtime's (untrusted): shown only when it passes the id rule.
            Some(c) => {
                provider_check(&current_registry(&self.settings)?, &c.provider).map_err(|reason| {
                    let shown = Some(c.model_id).filter(|m| crate::models::valid_model_id(m));
                    refused(shown.unwrap_or_default(), reason)
                })
            }
        }
    }

    /// Sets listed conversation `id`'s provider, model and thinking level (Pi Durable's
    /// `configure`; it applies from the conversation's next request, a run parked on an
    /// approval included). Returns the applied choice: the level clamped to the model's (pi-ai
    /// `clampThinkingLevel`). A model pi-ai does not list for that provider is a runtime
    /// `UnknownModel: …` error, an unlisted conversation `NotFound: …`.
    pub async fn configure_conversation(
        &self,
        id: &str,
        provider: &str,
        model_id: &str,
        thinking_level: &str,
    ) -> Result<AgentChoice, AgentError> {
        check_conversation_id(Some(id))?;
        let choice = checked(provider, model_id, thinking_level)?;
        self.sync_providers().await?;
        let v = self
            .call("configureConversation", json!([id, choice]))
            .await?;
        applied("configureConversation", v)
    }

    /// Listed conversation `id`'s own folder as the runtime records it (`None`: it started in
    /// another). Untrusted: a folder to offer, after
    /// [`check_folder`](crate::vfs::path::check_folder).
    pub async fn own_folder(&self, id: &str) -> Result<Option<String>, AgentError> {
        check_conversation_id(Some(id))?;
        let v = self.call("ownFolder", json!([id])).await?;
        Ok(v.as_str().map(str::to_owned))
    }

    /// Sets listed conversation `id`'s working directory (its agent `cwd`, Pi Durable's
    /// `configure`; from its next request). `folder` must have passed
    /// [`check_folder`](crate::vfs::path::check_folder). Not a folder: a runtime `invalid: …`
    /// error; an unlisted conversation: `NotFound: …`.
    pub async fn set_conversation_folder(&self, id: &str, folder: &str) -> Result<(), AgentError> {
        check_conversation_id(Some(id))?;
        self.call("setConversationFolder", json!([id, folder]))
            .await?;
        Ok(())
    }

    /// The stored default new conversations start from; `None` when none is stored or the row
    /// cannot be read (nothing is guessed, spec C5).
    pub fn default_agent(&self) -> Option<AgentChoice> {
        read_default(&self.settings.policy)
    }

    /// Stores the default new conversations start from, as [`Agent::configure_conversation`]
    /// would apply it (the runtime's `checkAgent`: `UnknownModel: …` for a model pi-ai does
    /// not list for that provider, the level clamped). Returns the stored choice. Conversations
    /// that exist keep theirs.
    pub async fn set_default_agent(
        &self,
        provider: &str,
        model_id: &str,
        thinking_level: &str,
    ) -> Result<AgentChoice, AgentError> {
        let choice = checked(provider, model_id, thinking_level)?;
        self.sync_providers().await?;
        let v = self.call("checkAgent", json!([choice])).await?;
        let stored = applied("checkAgent", v)?;
        store_default(&self.settings.policy, &stored)?;
        Ok(stored)
    }

    /// Makes the feed ([`Agent::ui_window`]) show listed conversation `id`; a restarted runtime
    /// keeps showing it. An unlisted id is a runtime `NotFound: …` error.
    pub async fn select_conversation(&self, id: &str) -> Result<(), AgentError> {
        check_conversation_id(Some(id))?;
        self.call("selectConversation", json!([id])).await?;
        *self
            .settings
            .selected
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(id.to_owned());
        Ok(())
    }

    /// The conversation the runtime shows (its boot's choice, or the last selection).
    pub fn selected_conversation(&self) -> Option<String> {
        self.settings
            .selected
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Renames (`title`, cleaned and cut by the runtime), pins and/or archives listed
    /// conversation `id`.
    pub async fn set_conversation_meta(
        &self,
        id: &str,
        title: Option<&str>,
        pinned: Option<bool>,
        archived: Option<bool>,
    ) -> Result<(), AgentError> {
        check_conversation_id(Some(id))?;
        let mut patch = serde_json::Map::new();
        if let Some(t) = title {
            patch.insert("title".into(), json!(t));
        }
        if let Some(p) = pinned {
            patch.insert("pinned".into(), json!(p));
        }
        if let Some(a) = archived {
            patch.insert("archived".into(), json!(a));
        }
        self.call("setConversationMeta", json!([id, patch])).await?;
        Ok(())
    }

    /// `(role, text)` of each user entry and each non-aborted, non-error assistant entry of the
    /// conversation shown.
    pub async fn transcript(&self) -> Result<Vec<(String, String)>, AgentError> {
        self.transcript_of(None).await
    }

    /// [`Agent::transcript`] of conversation `conversation` (default: the one shown).
    pub async fn transcript_of(
        &self,
        conversation: Option<&str>,
    ) -> Result<Vec<(String, String)>, AgentError> {
        check_conversation_id(conversation)?;
        let v = self.call("transcript", json!([conversation])).await?;
        let bad = || AgentError::BadResult(format!("transcript: {v}"));
        v.as_array()
            .ok_or_else(bad)?
            .iter()
            .map(|e| match (e["role"].as_str(), e["text"].as_str()) {
                (Some(r), Some(t)) => Ok((r.to_string(), t.to_string())),
                _ => Err(bad()),
            })
            .collect()
    }

    /// How often the work interrupted in an earlier process was cut off: the highest `restarts`
    /// among the task records recovered by `boot` (read from storage right after
    /// `Harness.open`, before anything is scheduled), the live task records now, and the
    /// `task_interrupted` reports since boot (tasks ended for crashes). Read it before
    /// [`Agent::resume`]: Durable clears a task's count once it progresses.
    pub async fn restart_count(&self) -> Result<u32, AgentError> {
        let v = self.call("restartCount", json!([])).await?;
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| AgentError::BadResult(format!("restartCount: {v}")))
    }

    /// Closes the agent: closes the harness and its storage in JS, stops the runtime, closes
    /// the host services (rolling back any open transaction, aborting in-flight requests),
    /// then releases the data directory. On `Ok` another agent can open it at once.
    ///
    /// The harness gets [`AgentConfig::close_timeout`] to close; past it the runtime is stopped
    /// anyway (Durable is crash-safe) and the result is [`AgentError::CloseTimeout`].
    /// That bounds the harness close only. The worst case is longer: a restart in flight is
    /// waited for first, then the runtime and egress shutdowns get up to 10 s each.
    ///
    /// Waits for a runtime restart in progress first. A runtime already discarded (poisoned,
    /// or closed by a failed restart) has no harness left to close. Every step runs even when
    /// an earlier one fails, and the first failure is returned; storage still in use then
    /// keeps the directory locked until its last owner is gone.
    pub async fn close(mut self) -> Result<(), AgentError> {
        // No recovery may start after this; one under way finishes in its own task first.
        // Waited for, since the task holds the `Diag` (and through its policy store, the
        // data directory) until it is dropped.
        self.recovery.abort();
        let _ = (&mut self.recovery).await;
        // Likewise the re-test pass, which holds the settings while a version is re-tested; a
        // version stopped mid-test keeps its old stamp and is re-tested at the next start.
        // Dropping its sandbox run releases the run's permit at once, while that sandbox's
        // engine may run on to the end of its current slice (the 2 s CPU slice; the bundle's
        // own load, which takes milliseconds, is capped at 20 s) before it stops: briefly two
        // sandbox heaps (each capped at 128 MiB), bounded by that slice.
        self.retests.abort();
        let _ = (&mut self.retests).await;
        self.waiting.abort();
        // Before the runtime stops: its death here is no crash to restart from.
        self.deaths.abort();
        let _ = (&mut self.deaths).await;
        // An install under way ends here: its generation is written, so the next start boots it.
        self.installer.abort();
        let _ = (&mut self.installer).await;
        // A switch waiting for idle (Settings' rollback) ends here, and one already restarting finishes first: neither
        // may hold the data directory or start a runtime once this returns.
        self.settings.closing.send_replace(true);
        let switch = self.settings.switch_lock.clone().lock_owned().await;
        let mut p = self.parts.write().await;
        let bound = self.settings.close_timeout;
        // The harness aborts its running calls: a host call waiting on a card keeps the card for
        // the call's rerun.
        p.broker.set_closing(true);
        let closed = if p.sqlite.is_none() {
            Ok(())
        } else {
            match tokio::time::timeout(bound, p.rt.call(MODULE, "close", "[]".into())).await {
                Ok(Ok(_) | Err(RuntimeError::Poisoned)) => Ok(()),
                Ok(Err(e)) => Err(e.into()),
                Err(_) => Err(AgentError::CloseTimeout(format!(
                    "harness did not close within {bound:?}"
                ))),
            }
        };
        let parts_closed = close_parts(&mut p).await;
        drop(p);
        // The runtime stopped: unbind Anytype and drop its key (Decision 13).
        self.settings.anytype.detach();
        // A sign-in refresh in flight holds the store, and through its policy store the data
        // directory: it completes and stores (F3), and is waited for, so the directory is free
        // on return. Egress is shut, so none starts after this; bounded by the exchange timeout.
        let bound = crate::providers::oauth::EXCHANGE_TIMEOUT + Duration::from_secs(5);
        if !self.settings.tokens.settle(bound).await {
            log::error!(target: "pidroid::agent", "a sign-in refresh did not end within {bound:?}");
        }
        // Dropping `self` drops the settings' `DataDir`; with storage closed it was the last.
        drop(switch);
        drop(self);
        closed.and(parts_closed)
    }

    /// Test-only: runs `body` as the body of an `async function` in a fresh module (loaded
    /// [`Trust::Untrusted`]) on the live runtime and returns its boundary-encoded result. The
    /// module binds the raw host table as `__host` (a module binding, never a global: the
    /// bundle deleted `globalThis.__host`), for probes of the host functions themselves.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_eval(&self, body: &str) -> Result<String, AgentError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "{}{}",
            crate::runtime::DEBUG_EVAL_PREFIX,
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let source = format!(
            "import {{ host as __host }} from \"{}\";\nexport async function run() {{\n{body}\n}}\n",
            DEBUG_HOST.0
        );
        self.with_runtime("debug", |rt| async move {
            rt.load_module(&name, source, Trust::Untrusted).await?;
            json_result(rt.call(&name, "run", "[]".into()).await?)
        })
        .await
    }

    /// Test-only: the agent bundle's chunks the current runtime loaded, in load order
    /// ([`AgentChunks::loaded`]).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_loaded_chunks(&self) -> Vec<String> {
        self.parts.read().await.modules.loaded()
    }

    /// Test-only: [`Refresher::force_mcp`] (the renewal `mcp_unauthorized` asks for, Phase 5
    /// Task 11); `Err` carries the refusal's text.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_force_mcp(
        &self,
        server: &str,
        stale_hash: [u8; 32],
    ) -> Result<crate::signin::refresh::ForceOutcome, String> {
        self.settings
            .tokens
            .force_mcp(server, stale_hash)
            .await
            .map_err(|e| e.to_string())
    }

    /// Test-only: calls host function `name` of the current runtime's table with `msg`, as JS
    /// would; `Err` carries the message JS would see (`"<Code>: <detail>"`).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_host_call(&self, name: &str, msg: Message) -> Result<Message, String> {
        // Held for the call, so a restart cannot close this storage under it.
        let p = self.parts.read().await;
        match p.host.get(name) {
            Some(f) => f(msg).await,
            None => Err(format!("no host function {name}")),
        }
    }

    /// Test-only: the current runtime's `device_call` flow ([`DeviceHost::run_for_test`]).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_device_host(&self) -> DeviceHost {
        let p = self.parts.read().await;
        device_host(&self.settings, &p.vfs)
    }

    /// Test-only: a clone of host function `name` of the current runtime. While it lives, the
    /// storage or egress it belongs to (and, for `sql_*`, the data-directory lock) stays open.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_host_fn(&self, name: &str) -> Option<crate::runtime::HostFn> {
        self.parts.read().await.host.get(name).cloned()
    }

    /// Test-only: the approval answers not yet delivered to their task.
    #[cfg(feature = "test-hooks")]
    pub fn debug_undelivered(&self) -> Result<Vec<Answered>, PolicyError> {
        self.settings.broker.undelivered()
    }

    /// Test-only: the names in the current runtime's host-function table, sorted.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_host_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.parts.read().await.host.keys().cloned().collect();
        names.sort();
        names
    }

    /// Test-only: the current runtime's SQLite host (`None` once closed). While it lives, the
    /// data-directory lock stays held.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_sqlite(&self) -> Option<Arc<SqliteHost>> {
        self.parts.read().await.sqlite.clone()
    }

    /// Test-only: loads ES module `source` as `name` ([`Trust::Untrusted`]) on the live runtime.
    /// `globalThis.__host` is there while it loads (and gone again after), so a second copy of
    /// the bundle's modules (the conformance bundle) captures the host table as the bundle does.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_load_module(&self, name: &str, source: &str) -> Result<(), AgentError> {
        let source = source.to_string();
        self.with_runtime("debug", |rt| async move {
            let show = format!(
                "import {{ host }} from \"{}\";\nglobalThis.__host = host;\n",
                DEBUG_HOST.0
            );
            let shown = format!("{}{name}", crate::runtime::DEBUG_SHOWN_PREFIX);
            rt.load_module(&shown, show, Trust::Untrusted).await?;
            let loaded = rt.load_module(name, source, Trust::Untrusted).await;
            let hide = "delete globalThis.__host;\n".to_string();
            rt.load_module(&format!("{name}-host-hidden"), hide, Trust::Untrusted)
                .await?;
            loaded
        })
        .await
    }

    /// Test-only: calls export `export` of module `module` with the boundary-encoded argument
    /// array `args_json`, and returns the boundary-encoded result.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_call(
        &self,
        module: &str,
        export: &str,
        args_json: &str,
    ) -> Result<String, AgentError> {
        let args = Message::json(args_json);
        self.with_runtime("debug", |rt| async move {
            json_result(rt.call(module, export, args).await?)
        })
        .await
    }

    /// Test-only: whether the runtime was ever replaced (poisoned by a limit and restarted).
    #[cfg(feature = "test-hooks")]
    pub async fn debug_runtime_restarted(&self) -> bool {
        self.parts.read().await.restart_took.is_some()
    }

    /// Test-only: discards the runtime by tripping its CPU budget (`while (true) {}`) and
    /// waits until a fresh one has booted. Returns the time from the trip to the reboot
    /// completing. Calls in flight get [`AgentError::RuntimeRestarted`].
    #[cfg(feature = "test-hooks")]
    pub async fn debug_poison_runtime(&self) -> Result<Duration, AgentError> {
        let res = self
            .with_runtime("debug", |rt| async move {
                rt.load_module(
                    "pidroid-debug-poison",
                    "while (true) {}".to_string(),
                    Trust::Untrusted,
                )
                .await
            })
            .await;
        match res {
            Err(AgentError::Runtime(RuntimeError::CpuBudgetExceeded)) => {
                Ok(self.parts.read().await.last_restart_took())
            }
            Ok(()) => Err(AgentError::BadResult("busy loop returned".into())),
            Err(e) => Err(e),
        }
    }

    async fn call(&self, export: &'static str, args: Value) -> Result<Value, AgentError> {
        let args = Message::json(args.to_string());
        let out = self
            .with_runtime(export, |rt| async move {
                json_result(rt.call(MODULE, export, args).await?)
            })
            .await?;
        serde_json::from_str(&out).map_err(|e| AgentError::BadResult(format!("{export}: {e}")))
    }

    /// Runs `op` on the current runtime. If the runtime turns out poisoned (or `op` poisons
    /// it), replaces it: the call that hit the limit gets that error, any other gets
    /// [`AgentError::RuntimeRestarted`].
    async fn with_runtime<T, F, Fut>(&self, call: &'static str, op: F) -> Result<T, AgentError>
    where
        F: FnOnce(Arc<dyn AgentRuntime>) -> Fut,
        Fut: Future<Output = Result<T, RuntimeError>>,
    {
        // A recovery under way decides whether there is a runtime to call.
        if let AgentState::Terminal(reason) = self.settings.diag.settled().await {
            return Err(AgentError::Terminal(reason));
        }
        // Not holding the lock while `op` runs: a restart must not wait for in-flight calls
        // (it is what ends them).
        let (rt, generation) = {
            let p = self.parts.read().await;
            (p.rt.clone(), p.generation)
        };
        match op(rt).await {
            Err(
                e @ (RuntimeError::Poisoned
                | RuntimeError::CpuBudgetExceeded
                | RuntimeError::HeapExhausted),
            ) => {
                restart(self.parts.clone(), self.settings.clone(), generation, call).await?;
                Err(match e {
                    RuntimeError::Poisoned => AgentError::RuntimeRestarted,
                    e => e.into(),
                })
            }
            res => {
                let out = res?;
                self.settings
                    .unattributed_trips
                    .store(0, std::sync::atomic::Ordering::SeqCst);
                Ok(out)
            }
        }
    }
}

/// Replaces the parts of `generation` (unless another caller already did): stops the old
/// runtime, closes its storage and egress, then builds and boots new ones.
///
/// The work runs in its own task, which holds the write lock throughout, so it always
/// finishes (or cleans up) even if the caller is dropped midway; otherwise a half-built
/// runtime could be left running over the database while the next caller opens another.
async fn restart(
    parts: Arc<RwLock<Parts>>,
    settings: Arc<Settings>,
    generation: u64,
    noticed: &'static str,
) -> Result<(), AgentError> {
    let mut p = parts.write_owned().await;
    if p.generation != generation {
        return Ok(());
    }
    let task = tokio::spawn(async move {
        let res = rebuild(&mut p, &settings, generation, noticed).await;
        // Settings first: once the write lock is released, `close` may find itself the
        // last owner of the data directory.
        drop(settings);
        drop(p);
        res
    });
    task.await
        .map_err(|e| AgentError::RestartFailed(format!("restart task failed: {e}")))?
}

/// The storage recovery task: for each attempt [`Diag`] makes due, waits its backoff, then
/// restarts the parts and reports the boot's outcome. Holds the agent only weakly between
/// attempts; `diag` (whose policy store holds the data directory) goes when the task is
/// aborted, at the agent's close or drop.
async fn recover(diag: Arc<Diag>, settings: Weak<Settings>, parts: Weak<RwLock<Parts>>) {
    loop {
        let attempt = diag.attempt_due().await;
        let Some(backoff) = settings.upgrade().map(|s| s.storage_backoff) else {
            return;
        };
        let wait = backoff[usize::from(attempt.clamp(1, 3)) - 1];
        tokio::time::sleep(wait).await;
        let (Some(settings), Some(parts)) = (settings.upgrade(), parts.upgrade()) else {
            return;
        };
        log::warn!(target: "pidroid::agent", "storage recovery attempt {attempt}");
        let generation = parts.read().await.generation;
        diag.boot_started();
        match restart(parts, settings, generation, "storageRecovery").await {
            Ok(()) => diag.booted(),
            Err(e) => diag.boot_failed(&e.to_string()),
        }
    }
}

/// Closes `p` and replaces it with freshly built and booted parts.
async fn rebuild(
    p: &mut Parts,
    settings: &Settings,
    generation: u64,
    noticed: &str,
) -> Result<(), AgentError> {
    let t0 = Instant::now();
    log::warn!(target: "pidroid::agent", "runtime poisoned; restarting it");
    note_trip(settings, p, false, noticed);
    // Stop the old harness first (bounded; a poisoned runtime answers at once), as `Agent::close`
    // does: its calls are aborted and nothing more is committed, so a host call waiting on a
    // card, released next by `close_parts`, reruns in the new runtime instead of failing.
    p.broker.set_closing(true);
    if p.sqlite.is_some() {
        let bound = settings.close_timeout;
        match tokio::time::timeout(bound, p.rt.call(MODULE, "close", "[]".into())).await {
            Ok(Ok(_) | Err(RuntimeError::Poisoned)) => {}
            Ok(Err(e)) => log::warn!(target: "pidroid::agent", "closing the old harness: {e}"),
            Err(_) => {
                log::warn!(target: "pidroid::agent", "the old harness did not close within {bound:?}")
            }
        }
    }
    close_parts(p).await?;
    // The conversations a Stop discarded this generation for (whoever restarts it). Entries of
    // another generation are dropped: theirs was replaced already. Kept until the restart
    // succeeds, so a retry of this generation's restart still finishes them.
    let stopped: Vec<String> = {
        let mut s = settings.stopped.lock().unwrap_or_else(|e| e.into_inner());
        s.retain(|(g, _)| *g == generation);
        s.iter().map(|(_, id)| id.clone()).collect()
    };
    let mut fresh = build_parts(settings, generation + 1, &stopped)
        .await
        .map_err(|e| match e {
            e @ AgentError::RestartFailed(_) => e,
            e @ (AgentError::Io(_)
            | AgentError::Policy(_)
            | AgentError::Surface(_)
            | AgentError::StorageFull) => {
                settings.diag.storage_fault();
                AgentError::RestartFailed(e.to_string())
            }
            e => AgentError::RestartFailed(e.to_string()),
        })?;
    // Every Stop recorded for this generation is finished in the fresh runtime ([`build_parts`]):
    // none is left to abort later, unrelated work.
    settings
        .stopped
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    fresh.restart_took = Some(t0.elapsed());
    log::warn!(target: "pidroid::agent", "runtime restarted in {:?}", t0.elapsed());
    *p = fresh;
    settings.generations.send_replace(generation + 1);
    Ok(())
}

/// The least time between two restarts [`watch_deaths`] makes: a runtime that keeps dying is
/// left to the next call, as before, rather than restarted in a loop.
const IDLE_RESTART_GAP: Duration = Duration::from_secs(60);

/// Restarts a runtime that died on its own (a runtime child that crashed, was killed by the
/// system, or broke the protocol) while nothing called it, so its timers and the work Durable
/// resumes do not wait for the next call (Phase 4 Task 12). Only runtimes that report their death
/// ([`AgentRuntime::death`]) are watched. A death that a restart or [`Agent::close`] caused is no
/// crash: a restart moves to the next generation first, and the close aborts this task before it
/// stops the runtime. At most one such restart per [`IDLE_RESTART_GAP`]; a death inside it waits
/// for the next call, which finds the runtime dead and restarts it. Ends with the agent.
async fn watch_deaths(settings: Weak<Settings>, parts: Weak<RwLock<Parts>>) {
    let Some(mut generations) = settings.upgrade().map(|s| s.generations.subscribe()) else {
        return;
    };
    let mut last_restart: Option<Instant> = None;
    loop {
        generations.borrow_and_update();
        let Some(lock) = parts.upgrade() else { return };
        let (generation, death) = {
            let p = lock.read().await;
            (p.generation, p.rt.death())
        };
        drop(lock);
        let died = async {
            match death {
                Some(mut d) => {
                    let _ = d.wait_for(|dead| *dead).await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = generations.changed() => {
                if changed.is_err() {
                    return;
                }
                continue;
            }
            () = died => {}
        }
        // A restart under way holds the write lock: wait for it, then see whether it already
        // replaced the runtime that died.
        let Some(lock) = parts.upgrade() else { return };
        if lock.read().await.generation != generation {
            continue;
        }
        let Some(s) = settings.upgrade() else { return };
        let recent = last_restart.is_some_and(|t| t.elapsed() < IDLE_RESTART_GAP);
        if recent || matches!(s.diag.state(), AgentState::Terminal(_)) {
            log::warn!(target: "pidroid::agent", "the runtime died; the next call restarts it");
            drop((lock, s));
        } else {
            log::warn!(target: "pidroid::agent", "the runtime died while idle; restarting it");
            last_restart = Some(Instant::now());
            match restart(lock, s, generation, "idle").await {
                Ok(()) => continue,
                Err(e) => log::error!(target: "pidroid::agent", "restarting the dead runtime: {e}"),
            }
        }
        // Left to the next call, holding nothing of the agent while it waits: wait until that
        // call (or anything else) restarts the runtime.
        if generations.changed().await.is_err() {
            return;
        }
    }
}

/// The running agent as an install or a rollback sees it ([`crate::jsbuild::InstallHost`]).
struct AgentHost {
    settings: Arc<Settings>,
    parts: Arc<RwLock<Parts>>,
    turns: Arc<watch::Sender<std::collections::HashMap<String, usize>>>,
}

impl AgentHost {
    fn env(self) -> crate::jsbuild::InstallEnv {
        crate::jsbuild::InstallEnv {
            root: self.settings.data_dir.root().to_path_buf(),
            proposals: self.settings.source_proposals.clone(),
            clock: self.settings.clock.clone(),
            lock: self.settings.switch_lock.clone(),
            host: Arc::new(self),
        }
    }
}

#[async_trait::async_trait]
impl crate::jsbuild::InstallHost for AgentHost {
    async fn when_idle(&self) -> bool {
        let mut closing = self.settings.closing.subscribe();
        let mut turns = self.turns.subscribe();
        let idle = tokio::select! {
            _ = closing.wait_for(|c| *c) => false,
            _ = turns.wait_for(|t| t.is_empty()) => true,
        };
        idle && !self.closed()
    }

    fn closed(&self) -> bool {
        *self.settings.closing.borrow()
    }

    async fn closing(&self) {
        let mut closing = self.settings.closing.subscribe();
        let _ = closing.wait_for(|c| *c).await;
    }

    fn checker(
        &self,
    ) -> (
        Arc<dyn crate::jsbuild::Evaluate>,
        crate::disk_space::DiskSpace,
    ) {
        // Its own status hub: the first-build screen's would cover the running app.
        let check = ShowingCheck {
            env: self.settings.candidate_env.clone(),
            status: Default::default(),
        };
        (Arc::new(check), self.settings.disk.clone())
    }

    /// Loads the active generation's build (the bytecode cache, else a build), makes its registry, import map, tool
    /// views and skills the running ones (the `DerivedRegistry` is replaced, never kept from the build that ran), then
    /// restarts the runtime onto it: Durable resumes what it had, as after any restart.
    async fn restart_onto_active(&self) -> Result<(), crate::jsbuild::RestartFailure> {
        use crate::jsbuild::RestartFailure;
        let s = &self.settings;
        // An in-app switch reports through its own caller (Settings or the Inbox), never on the first-build screen's hub:
        // that screen is for a start that has no app to show yet, and covers the running app otherwise.
        let mut inputs = s.js_inputs.clone();
        inputs.status = Default::default();
        // With storage low a failure is put down to it, so the generation is not set aside.
        let failure = |reason: String, retryable: bool| {
            if s.disk.low(s.data_dir.root()) {
                log::error!(target: "pidroid::agent", "the restart failed with storage low: {reason}");
                RestartFailure {
                    // Goes inside the parentheses of an install error's sentence.
                    reason: "your phone's storage is full".into(),
                    retryable: true,
                }
            } else {
                RestartFailure { reason, retryable }
            }
        };
        let (code, derived, key, _) = load_js(inputs, &s.data_dir).await.map_err(|e| match e {
            AgentError::JsBuild { message, retryable } => failure(message, retryable),
            e => failure(e.to_string(), false),
        })?;
        *s.js_code.write().unwrap_or_else(|e| e.into_inner()) = code.clone();
        *s.js_build.write().unwrap_or_else(|e| e.into_inner()) = key.clone();
        s.tests.set_bundle(code);
        crate::jsbuild::DerivedRegistry::global().set(derived.clone());
        install_build_skills(&s.data_dir, &derived, &key, s.skip_resources_sync).await;
        // The new build's built-in providers: egress's routes and keys follow before the restart,
        // whose boot lists them to the runtime.
        if let Err(e) = agent_secrets(s).refresh() {
            log::error!(target: "pidroid::agent", "reloading secrets for the new build: {e}");
        }
        let generation = self.parts.read().await.generation;
        // A boot that fails on storage says nothing about the code.
        let faults = s.diag.storage_faults();
        let restarted = restart(
            self.parts.clone(),
            self.settings.clone(),
            generation,
            "restart",
        )
        .await;
        // The built-ins' tool views came from the build: whoever reads them reads them again.
        s.extensions.touch();
        restarted.map_err(|e| {
            let storage = s.diag.storage_faults() != faults;
            failure(e.to_string(), storage)
        })
    }
}

/// Whether a start that failed with `e` may have failed for want of space: the other errors say what is wrong and
/// what to do themselves.
fn storage_may_be_why(e: &AgentError) -> bool {
    !matches!(
        e,
        AgentError::DataDirLocked
            | AgentError::Backup(
                crate::backup::BackupError::NoSpace { .. }
                    | crate::backup::BackupError::Newer { .. }
            )
            | AgentError::OriginRewriteUnsupported
            | AgentError::OriginRewriteNotLoopback(_)
    )
}

/// The wait before a proposal that could not be built just now is tried again; it doubles after each try.
const PROPOSAL_RETRY: Duration = Duration::from_secs(60);
/// Most tries of one build by one agent before its proposal is given up.
const PROPOSAL_TRIES: u32 = 5;
/// The wait before a notice that could not be written is tried again; it doubles after each try, up to
/// [`NOTICE_RETRY_MAX`].
const NOTICE_RETRY: Duration = Duration::from_secs(5);
const NOTICE_RETRY_MAX: Duration = Duration::from_secs(300);

/// Files notice `kind` with `reason`, Rust's text for the user. A full disk has no room for the notice either, so one
/// that cannot be filed is tried again while the agent lives.
fn notice_proposal(policy: &Arc<PolicyStore>, kind: NoticeKind, reason: &str) {
    file_source_notice(policy, kind, json!({ "reason": reason }));
}

/// [`notice_proposal`] for a failed install; `unchanged` adds that the running code is the one from before.
fn notice_not_installed(policy: &Arc<PolicyStore>, reason: &str, unchanged: bool) {
    let detail = json!({ "reason": reason, "unchanged": unchanged });
    file_source_notice(policy, NoticeKind::SourceInstallFailed, detail);
}

fn file_source_notice(policy: &Arc<PolicyStore>, kind: NoticeKind, detail: serde_json::Value) {
    log::warn!(target: "pidroid::agent", "a source change was not installed: {}", detail["reason"]);
    let Err(e) = policy.add_notice(kind, detail.clone()) else {
        return;
    };
    log::error!(target: "pidroid::agent", "filing the notice: {e}");
    let policy = Arc::downgrade(policy);
    tokio::spawn(async move {
        let mut wait = NOTICE_RETRY;
        loop {
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(NOTICE_RETRY_MAX);
            let Some(policy) = policy.upgrade() else {
                return;
            };
            if policy.add_notice(kind, detail.clone()).is_ok() {
                return;
            }
        }
    });
}

/// Installs the source change the user approved, whenever one waits ([`crate::jsbuild::install_snapshot`]); a failure is
/// an Inbox notice with the reason. First finishes the evaluation a stopped process left (`unfinished`). A build that
/// cannot run just now is tried [`PROPOSAL_TRIES`] times. Holds the agent only weakly between attempts.
async fn install_when_approved(
    settings: Weak<Settings>,
    parts: Weak<RwLock<Parts>>,
    turns: Arc<watch::Sender<std::collections::HashMap<String, usize>>>,
    mut unfinished: Option<crate::jsbuild::proposal_recovery::Unfinished>,
) {
    use crate::jsbuild::proposal_recovery::{build_approved, evaluate_again, Again, BuildFailure};
    let Some(mut changes) = settings.upgrade().map(|s| s.source_proposals.subscribe()) else {
        return;
    };
    // Failed tries since the last build that ran.
    let mut tries = 0;
    loop {
        let mut retry = false;
        if let (Some(settings), Some(u)) = (settings.upgrade(), unfinished.take()) {
            let again = evaluate_again(
                &settings.candidate_env,
                settings.data_dir.root(),
                &settings.source_proposals,
                u,
            )
            .await;
            match again {
                Again::Done(why) => {
                    tries = 0;
                    if let Some(why) = why {
                        notice_proposal(&settings.policy, NoticeKind::SourceProposalDropped, why);
                    }
                }
                Again::Retry(u) if tries + 1 < PROPOSAL_TRIES => {
                    unfinished = Some(u);
                    retry = true;
                }
                Again::Retry(u) => {
                    if let Some(why) = u.give_up(&settings.source_proposals) {
                        notice_proposal(&settings.policy, NoticeKind::SourceProposalDropped, why);
                    }
                }
            }
        }
        // Scoped so that nothing strong is held while waiting.
        {
            let (Some(strong), Some(strong_parts)) = (settings.upgrade(), parts.upgrade()) else {
                return;
            };
            if let Some(id) = strong.source_proposals.approved_id() {
                let policy = strong.policy.clone();
                let built = build_approved(
                    &strong.candidate_env,
                    strong.data_dir.root(),
                    &strong.source_proposals,
                    tries + 1 >= PROPOSAL_TRIES,
                )
                .await;
                match built {
                    Ok(()) => {
                        tries = 0;
                        let env = AgentHost {
                            settings: strong,
                            parts: strong_parts,
                            turns: turns.clone(),
                        }
                        .env();
                        match crate::jsbuild::install_snapshot(&env, &id).await {
                            Ok(generation) => {
                                log::info!(target: "pidroid::agent", "installed source generation {generation}")
                            }
                            Err(e) => notice_not_installed(
                                &policy,
                                &e.to_string(),
                                e.leaves_code_unsaid(),
                            ),
                        }
                    }
                    Err(BuildFailure::Failed(reason)) => {
                        tries = 0;
                        notice_not_installed(&policy, &reason, true);
                    }
                    Err(BuildFailure::Retry(why)) => {
                        log::warn!(target: "pidroid::agent", "building the approved change: {why}");
                        if tries == 0 {
                            notice_not_installed(
                                &policy,
                                "PiDroid could not build the change you approved just now. It will try again.",
                                true,
                            );
                        }
                        retry = true;
                    }
                }
            }
        }
        if retry {
            tries += 1;
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { return },
                _ = tokio::time::sleep(PROPOSAL_RETRY * 2u32.pow(tries - 1)) => {}
            }
        } else if changes.changed().await.is_err() {
            return;
        }
    }
}

impl Parts {
    #[cfg(feature = "test-hooks")]
    fn last_restart_took(&self) -> Duration {
        self.restart_took.unwrap_or_default()
    }
}

/// Phase timings of the latest [`Agent::start`] (test hooks: the `bootTimes` measurement): the
/// instant of the last mark and `(phase, ms)` per phase since.
#[cfg(feature = "test-hooks")]
static BOOT_PHASES: std::sync::Mutex<BootPhases> = std::sync::Mutex::new((None, Vec::new()));
/// [`BOOT_PHASES`]' value.
#[cfg(feature = "test-hooks")]
type BootPhases = (Option<Instant>, Vec<(&'static str, f64)>);

/// Ends boot phase `name` (test hooks; nothing otherwise): the time since the previous mark,
/// or since [`boot_phases_start`].
fn boot_phase(name: &'static str) {
    #[cfg(feature = "test-hooks")]
    {
        let mut g = BOOT_PHASES.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if let Some(t) = g.0 {
            g.1.push((name, (now - t).as_secs_f64() * 1000.0));
        }
        g.0 = Some(now);
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = name;
}

/// Starts a fresh set of boot phases (test hooks).
fn boot_phases_start() {
    #[cfg(feature = "test-hooks")]
    {
        *BOOT_PHASES.lock().unwrap_or_else(|e| e.into_inner()) = (Some(Instant::now()), Vec::new());
    }
}

/// The phases of the latest [`Agent::start`], in order (test hooks).
#[cfg(feature = "test-hooks")]
pub fn debug_boot_phases() -> Vec<(&'static str, f64)> {
    BOOT_PHASES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .1
        .clone()
}

/// Unpacks the bundled `/resources` tree when the app's copy changed ([`install_resources`]),
/// before the runtime boots. A failure is logged, not fatal: the agent runs without the docs, and
/// the next start tries again (the stamp is written last).
async fn install_bundled_resources(data_dir: &DataDir, skip_sync: bool) {
    let t0 = Instant::now();
    let vfs_root = data_dir.vfs_root();
    let res = tokio::task::spawn_blocking(move || {
        #[cfg(feature = "test-hooks")]
        if skip_sync {
            return crate::resources::install_resources_unsynced(&vfs_root);
        }
        let _ = skip_sync;
        install_resources(&vfs_root)
    })
    .await
    .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    match res {
        Ok(true) => log::info!(
            target: "pidroid::agent",
            "resources unpacked in {} ms",
            t0.elapsed().as_millis()
        ),
        Ok(false) => {}
        Err(e) => {
            log::error!(target: "pidroid::agent", "cannot install the bundled resources: {e}")
        }
    }
}

/// Installs the running build's skills under `/resources/skills` ([`crate::resources::install_skills`]). A failure is
/// logged, not fatal: the agent runs without them, and the next start tries again.
async fn install_build_skills(
    data_dir: &DataDir,
    derived: &Arc<crate::jsbuild::Derived>,
    key: &str,
    skip_sync: bool,
) {
    let (vfs_root, derived, key) = (data_dir.vfs_root(), derived.clone(), key.to_string());
    let res = tokio::task::spawn_blocking(move || {
        crate::resources::install_skills(&vfs_root, &derived.skills, &key, !skip_sync)
    })
    .await
    .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    if let Err(e) = res {
        log::error!(target: "pidroid::agent", "cannot install the built-in skills: {e}");
    }
}

/// Builds egress, storage and a runtime over `settings.data_dir`, loads the bundle, boots the
/// harness (which recovers any work interrupted earlier) and loads the active extensions
/// ([`load_extensions`]) before anything resumes (spec §7.2), so a start, a runtime restart and
/// a storage recovery all load them (P11).
///
/// The runtime boots paused, so the harness's wake timer cannot resume work before the
/// extensions are in; [`finish_parts`] then sets the pause flag Rust holds.
///
/// A runtime that trips while loading is discarded and the boot starts over: the version whose
/// code was on the stack is turned off ([`note_trip`]; a load that never ends turns off the
/// version loading), or, when no extension is named, the unattributed count grows until
/// extensions are skipped. Each pass therefore loads fewer versions or counts up, so this ends.
async fn build_parts(
    settings: &Settings,
    generation: u64,
    stopped: &[String],
) -> Result<Parts, AgentError> {
    loop {
        let mut parts = boot_parts(settings, generation).await?;
        if load_extensions(settings, &parts).await {
            settings
                .ext_commands
                .booted(settings.ext_tools.load_order());
            abort_stopped(&parts, stopped).await;
            finish_parts(settings, &parts).await;
            // A new runtime: a host call aborted from now on cancels its card.
            settings.broker.set_closing(false);
            return Ok(parts);
        }
        note_trip(settings, &parts, true, "start");
        close_parts(&mut parts).await?;
    }
}

/// The broker's `broker_check` (the `beforeTool` gate) with the Anytype rule first
/// ([`crate::egress::anytype_reach`]): a declared `net` request that would reach the Anytype
/// link's socket gets the `invalid` verdict with the refusal's text, so the JS gate fails the
/// call `CapabilityDenied: <text>` and no card is filed; it is audited as a refused `/net` use.
/// Egress refuses any hop there anyway; this keeps the user from being asked for it.
fn anytype_gate_fn(
    check: HostFn,
    mcp: Arc<McpState>,
    link: Arc<AnytypeLink>,
    audit: Arc<PolicyStore>,
) -> HostFn {
    Arc::new(
        move |msg: Message| match anytype_refusal(&msg.json, &mcp, &link) {
            Some((verb, path, text)) => {
                crate::policy::AuditSink::record(
                    &*audit,
                    crate::policy::AuditEvent {
                        ext: None,
                        kind: crate::policy::AuditKind::CapabilityDenied {
                            verb,
                            path,
                            conversation: None,
                            thread: None,
                        },
                    },
                );
                let reply = json!({ "verdict": "invalid", "detail": text }).to_string();
                async move { Ok(Message::json(reply)) }.boxed()
            }
            None => check(msg),
        },
    )
}

/// The verb, the path and the refusal text of the first declared `/net` request in
/// `broker_check` arguments `json` that the Anytype rule refuses, if any: its `args.url`, else
/// its path's origin.
fn anytype_refusal(
    json: &str,
    mcp: &McpState,
    link: &AnytypeLink,
) -> Option<(String, String, String)> {
    let args: Value = serde_json::from_str(json).ok()?;
    for r in args.get("requests")?.as_array()? {
        let Some(path) = r.get("path").and_then(Value::as_str) else {
            continue;
        };
        let Ok(parsed) = crate::broker::path::parse(path) else {
            continue;
        };
        if parsed.root() != crate::broker::path::Root::Net {
            continue;
        }
        let target = match r.pointer("/args/url").and_then(Value::as_str) {
            Some(u) => u.to_owned(),
            None => match parsed.display_origin() {
                Some(o) => format!("{o}/"),
                None => continue,
            },
        };
        let Ok(url) = url::Url::parse(&target) else {
            continue;
        };
        if let Err(e) = crate::egress::anytype_reach(mcp, link, &url, None, false) {
            let text = match e {
                crate::egress::EgressError::CapabilityDenied(t) => t,
                e => e.to_string(),
            };
            let verb = r.get("verb").and_then(Value::as_str).unwrap_or("read");
            return Some((verb.to_owned(), parsed.to_string(), text));
        }
    }
    None
}

/// [`build_parts`] up to the booted (paused) harness.
async fn boot_parts(settings: &Settings, generation: u64) -> Result<Parts, AgentError> {
    settings
        .code_started
        .store(false, std::sync::atomic::Ordering::SeqCst);
    settings
        .code_refused
        .store(false, std::sync::atomic::Ordering::SeqCst);
    #[cfg(feature = "test-hooks")]
    settings
        .boots
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    // The new runtime reports its extensions' tools and commands afresh, as it reports each MCP
    // server's connection.
    settings.ext_tools.clear();
    settings.ext_commands.booting();
    settings.mcp.runtime_started();
    // The Anytype link binds while a runtime runs; a restart (a discard, an idle death) keeps
    // it attached and Ready (preflight F5).
    let hook: Weak<dyn AnytypeHook> = Arc::downgrade(&settings.anytype_hook) as _;
    settings
        .anytype
        .attach_with(settings.egress_secrets.clone(), Some(hook));
    let egress = Arc::new(Egress::new(EgressConfig {
        secrets: settings.egress_secrets.clone(),
        model_routes: settings.model_routes.clone(),
        origin_rewrites: settings.origin_rewrites.clone(),
        #[cfg(feature = "test-hooks")]
        dns_overrides: settings.dns_overrides.clone(),
        budget: Some(settings.budget.clone()),
        mcp: settings.mcp.clone(),
        tokens: Some(settings.tokens.clone() as Arc<dyn TokenSource>),
        anytype: Some(settings.anytype.clone()),
        ..EgressConfig::new(settings.policy.clone(), settings.broker.clone())
    }));
    let sqlite = Arc::new(
        SqliteHost::in_data_dir(settings.data_dir.clone(), settings.policy.clone())
            .with_diag(settings.diag.clone()),
    );
    let vfs = Vfs::in_data_dir(
        settings.data_dir.clone(),
        settings.broker.clone(),
        settings.watch_backend,
        settings.shared.clone(),
        settings.disk.clone(),
    );
    let mut host = egress.clone().host_fns();
    host.extend(sqlite.clone().host_fns());
    host.extend(vfs.clone().host_fns());
    settings.broker.set_ext_tools(settings.ext_tools.clone());
    host.extend(settings.broker.host_fns());
    // A tool's declared `net` request to Anytype's socket gets no card (Decision 11).
    if let Some(check) = host.get("broker_check").cloned() {
        host.insert(
            "broker_check".into(),
            anytype_gate_fn(
                check,
                settings.mcp.clone(),
                settings.anytype.clone(),
                settings.policy.clone(),
            ),
        );
    }
    // Codemode's remote, one per runtime: its runs, and so their children, end with it.
    host.extend(
        CodemodeHost::new(
            wire::MAX_CODEMODE_VMS,
            settings.codemode_limits,
            settings.codemode_compute_ms,
            settings.codemode_spawner.clone(),
        )
        .host_fns(),
    );
    host.extend(settings.diag.clone().host_fns());
    host.extend(crate::html_text::host_fns(
        settings.converter.clone(),
        settings.convert_timeout,
    ));
    host.extend(crate::redact::host_fns(settings.secrets.clone()));
    host.extend(crate::zone::host_fns(settings.clock.clone()));
    host.extend(crate::images::host_fns(
        settings.converter.clone(),
        settings.prepare_timeout,
    ));
    host.insert(
        "wake_changed".into(),
        wake_changed_fn(settings.wake.clone()),
    );
    host.insert(
        "ui_conversation".into(),
        ui_conversation_fn(
            settings.ui_window.clone(),
            settings.customs.clone(),
            settings.extensions.clone(),
        ),
    );
    host.insert(
        "ui_conversations".into(),
        ui_conversations_fn(settings.conversations.clone()),
    );
    // `skills_check`, `ui_skills` and `skills_extension_dirs`: the `skills` built-in's only
    // ([`crate::skills`]).
    host.extend(settings.skills.host_fns());
    // `skill_propose`: the `skills` built-in's `propose_skill` (plan 2d Task 6).
    host.insert(
        "skill_propose".into(),
        settings.skills.propose_host_fn(vfs.clone()),
    );
    host.insert(
        "run_failed".into(),
        run_failed_fn(settings.policy.clone(), settings.conversations.clone()),
    );
    host.insert(
        "ext_faulted".into(),
        ext_faulted_fn(
            settings.policy.clone(),
            settings.extensions.clone(),
            settings.clock.clone(),
        ),
    );
    host.insert(
        "user_instructions_get".into(),
        user_instructions_get_fn(settings.data_dir.root().to_path_buf()),
    );
    let device = device_host(settings, &vfs);
    host.insert(
        "device_read".into(),
        crate::device::read_host_fn(device.clone()),
    );
    host.insert(
        "device_online".into(),
        crate::device::online_host_fn(settings.device.clone()),
    );
    host.insert("device_call".into(), crate::device::host_fn(device));
    host.insert(
        "ext_propose".into(),
        crate::ext::proposal::host_fn(
            vfs.clone(),
            settings.extensions.clone(),
            settings.tests.clone(),
            settings.builds.clone(),
            proposal_caller(settings),
            egress.clone(),
        ),
    );
    // `edit_extension` (plan 2d Task 7, owner answer 13): the install flow's built-in copies an
    // installed version back into a draft.
    host.insert(
        "ext_edit".into(),
        crate::ext::proposal::edit_host_fn(
            vfs.clone(),
            settings.extensions.clone(),
            proposal_caller(settings),
        ),
    );
    // `propose_source_change`: the `source-edit` built-in's only.
    host.insert(
        "source_propose".into(),
        crate::jsbuild::proposal::propose_host_fn(
            vfs.clone(),
            settings.data_dir.root().to_path_buf(),
            settings.source_proposals.clone(),
            settings.broker.clone(),
            settings.candidate_env.clone(),
        ),
    );
    host.insert(
        "surface_update".into(),
        surface_update_fn(
            settings.broker.clone(),
            settings.known.clone(),
            settings.surfaces.clone(),
            settings.clock.clone(),
        ),
    );
    // `mcp_config`, `mcp_status` and `mcp_unauthorized`: the `mcp-http` built-in's only (plan
    // 2e Task 6, Phase 5 Task 11).
    host.extend(crate::mcp::host::host_fns(crate::mcp::host::McpHost {
        state: settings.mcp.clone(),
        policy: settings.policy.clone(),
        secrets: settings.egress_secrets.clone(),
        config_dir: settings.data_dir.config_dir(),
        known: settings.known.clone(),
        anytype: settings.anytype.clone(),
        tokens: settings.tokens.clone(),
        clock: settings.broker.clock(),
    }));
    host.insert(
        "ext_runtime_tools".into(),
        ext_runtime_tools_fn(settings.ext_tools.clone()),
    );
    host.insert(
        "ui_slot_set".into(),
        ui_slot_set_fn(
            settings.broker.clone(),
            settings.known.clone(),
            settings.ext_tools.clone(),
            settings.surfaces.clone(),
            settings.clock.clone(),
        ),
    );
    host.insert(
        "ui_slots_declare".into(),
        ui_slots_declare_fn(
            settings.broker.clone(),
            settings.known.clone(),
            settings.ext_tools.clone(),
            settings.surfaces.clone(),
            settings.clock.clone(),
        ),
    );
    host.insert(
        "ui_run_notice".into(),
        crate::ui_runs::notice_host_fn(settings.broker.clone(), settings.run_notices.clone()),
    );
    let extensions = settings.extensions.clone();
    let versions = settings.extensions.clone();
    host.insert(
        "ui_run_refused".into(),
        crate::ui_runs::refused_host_fn(settings.run_notices.clone(), move |ext| {
            crate::jsbuild::derived::current()
                .builtins
                .contains_key(ext)
                || match extensions.versions() {
                    Ok(versions) => versions.iter().any(|v| v.name == ext),
                    Err(e) => {
                        log::error!(target: "pidroid::agent", "the installed extensions: {e}");
                        false
                    }
                }
        }),
    );
    host.insert(
        "ui_custom_show".into(),
        crate::ui_runs::custom_show_host_fn(
            settings.broker.clone(),
            settings.ext_tools.clone(),
            move |ext| {
                if crate::jsbuild::derived::current()
                    .builtins
                    .contains_key(ext)
                {
                    // A call waiting on a built-in's dialog outlives an update of PiDroid.
                    return String::new();
                }
                match versions.active() {
                    Ok(all) => all
                        .into_iter()
                        .find(|v| v.name == ext)
                        .map(|v| v.version)
                        .unwrap_or_default(),
                    Err(e) => {
                        log::error!(target: "pidroid::agent", "the installed extensions: {e}");
                        String::new()
                    }
                }
            },
        ),
    );
    host.insert(
        "ui_commands".into(),
        crate::ui_runs::commands_host_fn(settings.ext_commands.clone()),
    );
    host.insert(
        "ui_slot_update".into(),
        ui_slot_update_fn(
            settings.broker.clone(),
            settings.known.clone(),
            settings.ext_tools.clone(),
            settings.surfaces.clone(),
        ),
    );
    host.insert(
        "surface_apply".into(),
        surface_apply_fn(
            settings.broker.clone(),
            settings.known.clone(),
            settings.ext_tools.clone(),
            settings.surfaces.clone(),
            settings.clock.clone(),
        ),
    );

    // `spawn` blocks until the runtime thread is up.
    let limits = settings.limits;
    let retry_base_delay_ms = settings.retry_base_delay_ms;
    // A conversation boot creates (none listed) starts from the stored default. Boot creates
    // none (`null`) without one (nothing is guessed, C5), while its provider fails the
    // no-fallback checks 1–2, or (the runtime's check) while pi-ai does not list its model.
    let registry = current_registry(settings)?;
    let default =
        read_default(&settings.policy).filter(|c| provider_check(&registry, &c.provider).is_ok());
    // Every shipped built-in and saved custom provider, each keyed one with its placeholder.
    let providers = registry.boot_providers();
    let cwd = settings.cwd.clone();
    let ui_window_min = settings.ui_window_min;
    let wake_recheck_ms = settings.wake_recheck_ms;
    let debug_tools = settings.debug_tools;
    let debug_mcp_off = settings.debug_mcp_off;
    #[cfg(feature = "test-hooks")]
    {
        let gate = settings.debug_hold_boot.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
    }
    let selected = settings
        .selected
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let factory = settings.runtime_factory.clone();
    let table = host.clone();
    // The bundle's code (built on the phone, [`load_js`]). A runtime in this process reads the
    // chunks' bytecode from the core's source; one in a child process is sent the bytes below,
    // and the core names a chunk only (the child imports it by name).
    let code = settings
        .js_code
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let chunks_in_core = factory.chunks_in_core();
    let refused = || {
        settings
            .code_refused
            .store(true, std::sync::atomic::Ordering::SeqCst)
    };
    // Without an in-process engine (the release library) every runtime is a child process.
    #[cfg(feature = "in-process-runtime")]
    let modules = Arc::new(if chunks_in_core {
        AgentChunks::with_bundle(ExtModules::new(), &code).inspect_err(|_| refused())?
    } else {
        AgentChunks::new(ExtModules::new(), code.chunk_names())
    });
    #[cfg(not(feature = "in-process-runtime"))]
    let modules = Arc::new(AgentChunks::new(ExtModules::new(), code.chunk_names()));
    let module_source = modules.clone();
    let rt = tokio::task::spawn_blocking(move || factory.spawn(limits, table, module_source))
        .await
        .map_err(|e| RuntimeError::Js(format!("runtime start panicked: {e}")))??;
    boot_phase("runtime_spawn");
    let mut parts = Parts {
        rt,
        host,
        sqlite: Some(sqlite),
        egress: Some(egress),
        vfs,
        broker: settings.broker.clone(),
        modules,
        generation,
        restart_took: None,
        limit_recorded: Default::default(),
    };
    let rt = parts.rt.clone();
    let boot_timeout = settings.boot_timeout;
    let refused_flag = &settings.code_refused;
    settings
        .code_started
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let booted = tokio::time::timeout(boot_timeout, async move {
        #[cfg(feature = "test-hooks")]
        rt.load_module(DEBUG_HOST.0, DEBUG_HOST.1.into(), Trust::Bundled)
            .await?;
        if !chunks_in_core {
            // The chunks first, kept by the child for the entry's imports; then the entry, which
            // it evaluates.
            for (name, bytes) in &code.chunks {
                rt.load_bytecode(name, bytes.clone(), Trust::Bundled)
                    .await
                    .inspect_err(|_| refused_flag.store(true, std::sync::atomic::Ordering::SeqCst))?;
            }
        }
        rt.load_bytecode(MODULE, code.entry.clone(), Trust::Bundled)
            .await
            .inspect_err(|_| refused_flag.store(true, std::sync::atomic::Ordering::SeqCst))?;
        boot_phase("load");
        // The JavaScript must speak the core's interface (an edit can change the number it gives) before
        // anything else of it runs.
        check_interface_version(rt.as_ref(), MODULE).await?;
        rt.load_module(HOST_CHECK.0, HOST_CHECK.1.into(), Trust::Bundled)
            .await?;
        if rt.call(HOST_CHECK.0, "gone", "[]".into()).await?.json != "true" {
            return Err(RuntimeError::Js(
                "the agent bundle left the raw host functions or the call-lookup setter on globalThis"
                    .into(),
            )
            .into());
        }
        let mut cfg = json!({
            "dbName": HARNESS_DB,
            "default": default,
            "providers": providers,
        });
        // The built-in skills the harness lists (their files are installed under `/resources/skills`).
        cfg["builtinSkills"] = json!(crate::jsbuild::derived::current()
            .skills
            .iter()
            .map(|s| json!({"name": s.name, "description": s.description}))
            .collect::<Vec<_>>());
        if let Some(ms) = retry_base_delay_ms {
            cfg["retryBaseDelayMs"] = json!(ms);
        }
        if let Some(cwd) = cwd {
            cfg["cwd"] = json!(cwd);
        }
        if let Some(min) = ui_window_min {
            cfg["uiWindowMin"] = json!(min);
        }
        if let Some(ms) = wake_recheck_ms {
            cfg["wakeRecheckMs"] = json!(ms);
        }
        if debug_tools {
            cfg["debugTools"] = json!(true);
        }
        if debug_mcp_off {
            cfg["mcpOff"] = json!(true);
        }
        // Always paused at boot: nothing resumes before the extensions load (finish_parts).
        cfg["paused"] = json!(true);
        if let Some(id) = selected {
            cfg["conversationId"] = json!(id);
        }
        let args = Message::json(json!([cfg]).to_string());
        let shown = rt.call(MODULE, "boot", args).await?;
        boot_phase("js_boot");
        Ok::<_, AgentError>(serde_json::from_str::<String>(&shown.json).ok())
    })
    .await
    .unwrap_or_else(|_| {
        Err(AgentError::RestartFailed(format!(
            "boot did not finish within {boot_timeout:?}"
        )))
    });
    match booted {
        Err(e) => {
            // Close what was opened, so a retry does not race these connections.
            let _ = close_parts(&mut parts).await;
            return Err(e);
        }
        // The conversation the feed shows; untrusted, so only a well-formed id (never root's)
        // is kept.
        Ok(shown) => {
            if let Some(id) = shown.filter(|id| visible_conversation_id(id)) {
                *settings.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
            }
        }
    }
    Ok(parts)
}

/// What a runtime's `device_call` and `device_read` work with, over its VFS `vfs`. The broker
/// lists a choices source's items for its picker through the same device (P9).
fn device_host(settings: &Settings, vfs: &Arc<Vfs>) -> DeviceHost {
    if let Some(device) = &settings.device {
        settings
            .broker
            .set_choices(Arc::new(crate::device::choices::DeviceChoices {
                device: device.clone(),
                sources: crate::device::decl::sources(),
            }));
    }
    DeviceHost {
        device: settings.device.clone(),
        broker: settings.broker.clone(),
        vfs: vfs.clone(),
        clock: settings.clock.clone(),
        rates: settings.rate_windows.clone(),
        known: settings.known.clone(),
    }
}

/// Stop, finished ([`Agent::stop_turn`]): aborts the work of each conversation in `stopped`
/// (those a Stop discarded the previous runtime for) in this fresh runtime, which booted with
/// Durable's scheduling off. Called before anything can turn it on: before [`finish_parts`],
/// whose answer delivery signals Durable (`Harness.signal` enables scheduling), and while the
/// restart holds the parts' write lock, so no `resume`, `submit` or other call reaches the
/// runtime first. Durable's `Conversation.abort()` commits the abort mark before it enables
/// scheduling, so the run `Harness.open` recovered as pending ends `aborted` without running.
async fn abort_stopped(parts: &Parts, stopped: &[String]) {
    for id in stopped {
        let call = parts.rt.call(
            MODULE,
            "abortAfterDiscard",
            Message::json(json!([id]).to_string()),
        );
        match tokio::time::timeout(STOP_GRACE, call).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                log::warn!(target: "pidroid::agent", "aborting a stopped conversation: {e}")
            }
            Err(_) => {
                log::warn!(target: "pidroid::agent", "aborting a stopped conversation took over {STOP_GRACE:?}")
            }
        }
    }
}

/// The rest of [`build_parts`], once the extensions are loaded: a bounded wait for the models of
/// the work about to run, the pause flag pushed again, and answers recorded while no runtime ran
/// delivered.
async fn finish_parts(settings: &Settings, parts: &Parts) {
    // Answers recorded while no runtime ran (or whose delivery failed), to approvals and to dialogs, and
    // dialogs no answer can come for, delivered below.
    let answers = settings.broker.undelivered().unwrap_or_else(|e| {
        log::error!(target: "pidroid::agent", "undelivered answers unreadable: {e}");
        Vec::new()
    });
    let lost_dialogs = sweep_tool_dialogs(settings, parts).await;
    let dialogs = deliverable_dialogs(settings);
    // Before the answers and the first `resume`, which start work: a run whose model pi-ai does
    // not list yet would end at once. One wait covers all of it, however many answers there are.
    let answered: Vec<&str> = answers
        .iter()
        .map(|a| a.task_id.as_str())
        .chain(dialogs.iter().map(|d| d.task_id.as_str()))
        .chain(lost_dialogs.iter().map(String::as_str))
        .collect();
    let args = Message::json(json!([answered]).to_string());
    if let Err(e) = parts.rt.call(MODULE, "awaitPendingModels", args).await {
        log::warn!(target: "pidroid::agent", "waiting for the models of pending work: {e}");
    }
    // The runtime booted paused; the awake cap's flag as it stands now (a write whose call was
    // lost to this restart left only the flag, so the last write wins).
    let now_paused = settings
        .scheduling_paused
        .load(std::sync::atomic::Ordering::SeqCst);
    let args = Message::json(json!([now_paused]).to_string());
    if let Err(e) = parts.rt.call(MODULE, "setPaused", args).await {
        log::error!(target: "pidroid::agent", "setPaused after boot: {e}");
    }
    for a in &answers {
        deliver_answer(&parts.rt, &settings.broker, a, true).await;
    }
    deliver_dialogs(settings, parts, &dialogs, true).await;
    for task_id in &lost_dialogs {
        // A tool call asks one dialog, its first.
        tell_dialog(settings, parts, task_id, 1, &DialogEnd::Lost, true).await;
    }
    sweep_runs(settings, parts).await;
    refresh_blocked_notice(settings, parts).await;
}

/// The runtime's live `pidroid.ext-run` tasks (`liveRuns`).
#[derive(serde::Deserialize)]
struct LiveRun {
    #[serde(rename = "taskId")]
    task_id: String,
    sleeping: bool,
}

/// Brings the stored extension runs in step with the runtime's tasks at each boot: a stored
/// run whose task is gone or ended is forgotten (the process died before it reported its
/// end); a run parked on a dialog with no stored record (it lost it while no runtime ran) is
/// aborted, since nothing can answer it; and runs of an extension turned off or replaced
/// meanwhile are aborted ([`abort_outdated_runs`]). A run still starting (not yet past its
/// gate) has no record yet and is left alone.
async fn sweep_runs(settings: &Settings, parts: &Parts) {
    let live = match parts
        .rt
        .call(MODULE, "liveRuns", Message::json("[]"))
        .await
        .and_then(json_result)
        .map(|out| serde_json::from_str::<Vec<LiveRun>>(&out))
    {
        Ok(Ok(live)) => live,
        Ok(Err(e)) => {
            log::error!(target: "pidroid::agent", "liveRuns: {e}");
            return;
        }
        Err(e) => {
            log::warn!(target: "pidroid::agent", "listing extension runs: {e}");
            return;
        }
    };
    let stored = match settings.broker.runs().stored_runs() {
        Ok(s) => s,
        Err(e) => {
            log::error!(target: "pidroid::agent", "reading the stored extension runs: {e}");
            return;
        }
    };
    for run in stored
        .iter()
        // `live` lists runs only: a tool call's row ends with the call.
        .filter(|r| r.kind == CallKind::Run && !live.iter().any(|l| l.task_id == r.task_id))
    {
        if let Err(e) = settings.broker.cancel_task(&run.task_id) {
            log::error!(target: "pidroid::agent", "forgetting ended run {}: {e}", run.task_id);
        }
    }
    let orphans: Vec<String> = live
        .into_iter()
        .filter(|l| l.sleeping && !stored.iter().any(|r| r.task_id == l.task_id))
        .map(|l| l.task_id)
        .collect();
    abort_runs(settings, parts, orphans).await;
    abort_outdated_runs(settings, parts).await;
}

#[derive(serde::Deserialize)]
struct LiveToolCall {
    #[serde(rename = "taskId")]
    task_id: String,
    asking: bool,
}

/// Brings the tool calls' stored dialogs in step with the runtime's tasks at each boot: the row
/// of a call that is gone or ended is forgotten. Returns the calls that sleep on a dialog with no
/// stored one (a restore dropped it): the caller tells them the user cancelled, since nothing
/// else can answer them.
async fn sweep_tool_dialogs(settings: &Settings, parts: &Parts) -> Vec<String> {
    let live = match parts
        .rt
        .call(MODULE, "liveToolCalls", Message::json("[]"))
        .await
        .and_then(json_result)
        .map(|out| serde_json::from_str::<Vec<LiveToolCall>>(&out))
    {
        Ok(Ok(live)) => live,
        Ok(Err(e)) => {
            log::error!(target: "pidroid::agent", "liveToolCalls: {e}");
            return Vec::new();
        }
        Err(e) => {
            log::warn!(target: "pidroid::agent", "listing tool calls: {e}");
            return Vec::new();
        }
    };
    let runs = settings.broker.runs();
    let stored = match runs.stored_runs() {
        Ok(s) => s,
        Err(e) => {
            log::error!(target: "pidroid::agent", "reading the stored dialogs: {e}");
            return Vec::new();
        }
    };
    for row in stored
        .iter()
        .filter(|r| r.kind == CallKind::Tool && !live.iter().any(|l| l.task_id == r.task_id))
    {
        if let Err(e) = settings.broker.cancel_task(&row.task_id) {
            log::error!(target: "pidroid::agent", "forgetting ended call {}: {e}", row.task_id);
        }
    }
    live.into_iter()
        .filter(|c| c.asking && runs.open_inputs(&c.task_id).is_ok_and(|n| n.is_empty()))
        .map(|c| c.task_id)
        .collect()
}

/// How a dialog ends for the run or call that shows it.
pub(crate) enum DialogEnd {
    /// The user tapped a button, whose action this is, with the device in time zone `zone`.
    Answered {
        action: Value,
        at_ms: i64,
        zone: TimeZone,
    },
    /// The user dismissed it.
    Dismissed { at_ms: i64 },
    /// Nothing can answer it: its extension was turned off or replaced, or a restore dropped it. The run is told
    /// what a dismissal tells it, but the user did not dismiss it.
    Lost,
}

impl DialogEnd {
    /// The user's answer at `at_ms` in `zone` (`None`: dismissed).
    fn of(action: Option<Value>, at_ms: i64, zone: TimeZone) -> Self {
        match action {
            None => Self::Dismissed { at_ms },
            Some(action) => Self::Answered {
                action,
                at_ms,
                zone,
            },
        }
    }

    /// What the run's handler gets.
    fn action(&self) -> Value {
        match self {
            Self::Answered { action: a, .. } => json!({"name": a["name"], "context": a["context"]}),
            Self::Dismissed { .. } | Self::Lost => Value::Null,
        }
    }
}

#[cfg(test)]
mod dialog_end_tests {
    use super::*;

    #[test]
    fn a_run_is_told_the_name_and_context_only() {
        let tap = json!({"name": "ok", "context": {"a": 1}, "sourceComponentId": "send"});
        assert_eq!(
            DialogEnd::of(Some(tap), 1, TimeZone::UTC).action(),
            json!({"name": "ok", "context": {"a": 1}})
        );
        assert_eq!(DialogEnd::of(None, 1, TimeZone::UTC).action(), Value::Null);
        assert_eq!(DialogEnd::Lost.action(), Value::Null);
    }
}

/// Tells the runtime, through `call` (its `answerRun`), how dialog `n` of task `task_id` ended, then ends the dialog.
/// Until then its ask keeps the surface and the answer, so that telling the runtime again is always possible. A task
/// that ended meanwhile is forgotten. An error of the live runtime means that it stored nothing. The runtime waits for
/// the model of the task's conversation as for an approval ([`deliver_answer`]), unless `model_awaited`.
/// With the answer goes what the chat keeps of the dialog ([`RunRoutes::exchange`]).
///
/// [`RunRoutes::exchange`]: crate::ui_runs::RunRoutes::exchange
async fn end_dialog<Fut>(
    broker: &Broker,
    task_id: &str,
    n: u32,
    end: &DialogEnd,
    model_awaited: bool,
    call: impl FnOnce(Value) -> Fut,
) -> Result<(), AgentError>
where
    Fut: Future<Output = Result<Value, AgentError>>,
{
    // The answer matters more than its trace in the chat: it goes also when that cannot be written.
    let exchange = broker
        .runs()
        .exchange(task_id, n, end)
        .unwrap_or_else(|e| {
            log::error!(target: "pidroid::agent", "dialog {n} of {task_id} leaves no entry in the chat: {e}");
            None
        });
    let v = call(json!([task_id, n, end.action(), model_awaited, exchange])).await?;
    match v.as_str() {
        Some("delivered" | "duplicate") => {}
        Some("closed" | "not_found") => {
            broker.cancel_task(task_id)?;
        }
        _ => return Err(AgentError::BadResult(format!("answerRun: {v}"))),
    }
    broker.runs().end_input(task_id, n)?;
    Ok(())
}

/// [`end_dialog`] in the runtime of `parts`; a failure is logged and leaves the dialog as it is.
async fn tell_dialog(
    settings: &Settings,
    parts: &Parts,
    task_id: &str,
    n: u32,
    end: &DialogEnd,
    model_awaited: bool,
) {
    let told = end_dialog(
        &settings.broker,
        task_id,
        n,
        end,
        model_awaited,
        |args| async move {
            let out = parts
                .rt
                .call(MODULE, "answerRun", Message::json(args.to_string()))
                .await
                .and_then(json_result)?;
            serde_json::from_str(&out).map_err(|e| AgentError::BadResult(format!("answerRun: {e}")))
        },
    )
    .await;
    if let Err(e) = told {
        log::warn!(target: "pidroid::agent", "ending dialog {n} of {task_id}: {e}");
    }
}

/// Whether extension `ext`'s code is in the runtime: a built-in's always is.
fn is_loaded(settings: &Settings, ext: &str) -> bool {
    crate::jsbuild::derived::current()
        .builtins
        .contains_key(ext)
        || settings.known.contains(ext)
}

/// The answered dialogs whose run was not told and can take the answer now: its extension is loaded, in the version
/// it started on. The others keep their answer until the extension is loaded, or end with their run
/// ([`abort_outdated_runs`]).
fn deliverable_dialogs(settings: &Settings) -> Vec<AnsweredInput> {
    let mut dialogs = settings
        .broker
        .runs()
        .undelivered_inputs()
        .unwrap_or_else(|e| {
            log::error!(target: "pidroid::agent", "undelivered dialog answers unreadable: {e}");
            Vec::new()
        });
    dialogs.retain(|d| {
        is_loaded(settings, &d.ext) && !is_outdated(settings, d.kind, &d.ext, &d.version)
    });
    dialogs
}

/// Gives the runtime of `parts` the stored answers to `dialogs`, all at once, since each may wait for its
/// conversation's model.
async fn deliver_dialogs(
    settings: &Settings,
    parts: &Parts,
    dialogs: &[AnsweredInput],
    model_awaited: bool,
) {
    futures::future::join_all(dialogs.iter().map(|d| async move {
        let end = DialogEnd::of(d.action.clone(), d.at_ms, d.zone.clone());
        tell_dialog(settings, parts, &d.task_id, d.n, &end, model_awaited).await;
    }))
    .await;
}

/// Aborts extension runs `ids`: Rust's records end first ([`Broker::cancel_task`]: their
/// leases, cards, stored rows and dialogs), then the runtime aborts their tasks (`abortRuns`).
async fn abort_runs(settings: &Settings, parts: &Parts, ids: Vec<String>) {
    if ids.is_empty() {
        return;
    }
    for id in &ids {
        if let Err(e) = settings.broker.cancel_task(id) {
            log::error!(target: "pidroid::agent", "ending run {id}: {e}");
        }
    }
    let args = Message::json(json!([ids]).to_string());
    if let Err(e) = parts.rt.call(MODULE, "abortRuns", args).await {
        log::warn!(target: "pidroid::agent", "aborting extension runs: {e}");
    }
}

/// Ends what tool call `task_id` asks, if anything, as [`DialogEnd::Lost`], an answer that was not delivered included.
async fn lose_dialogs(settings: &Settings, parts: &Parts, task_id: &str) {
    let open = match settings.broker.runs().open_inputs(task_id) {
        Ok(open) => open,
        Err(e) => {
            log::error!(target: "pidroid::agent", "reading the dialog of call {task_id}: {e}");
            return;
        }
    };
    for n in open {
        tell_dialog(settings, parts, task_id, n, &DialogEnd::Lost, false).await;
    }
}

/// Whether a run or call that `ext` started on `version` cannot go on as it began, since the extension is off or
/// has another version now. A built-in's tool call (no version recorded) always can, and so can one whose
/// extension cannot be looked up.
fn is_outdated(settings: &Settings, kind: CallKind, ext: &str, version: &str) -> bool {
    if kind == CallKind::Tool && version.is_empty() {
        return false;
    }
    match current_run_version(settings, ext) {
        Ok(current) => current.as_deref() != Some(version),
        Err(e) => {
            log::error!(target: "pidroid::agent", "the version of {ext}: {e}");
            false
        }
    }
}

/// Aborts every stored extension run whose extension no longer has the version it started on
/// (spec §5.6: it was turned off, uninstalled, or another version was made active), so a rerun
/// never replays a dialog's answers into changed code, and drops the pending routes of such
/// runs, whose gate then refuses them. A store that cannot be read leaves the runs as they are.
async fn abort_outdated_runs(settings: &Settings, parts: &Parts) {
    let runs = settings.broker.runs();
    runs.forget_routes_where(|r| is_outdated(settings, r.kind(), &r.ext, &r.version));
    let stored = match runs.stored_runs() {
        Ok(stored) => stored,
        Err(e) => {
            log::error!(target: "pidroid::agent", "reading the stored extension runs: {e}");
            return;
        }
    };
    // A tool call whose extension was turned off or replaced cannot go on as it asked: its
    // dialog is cancelled. A built-in's (no version recorded) stays. All at once, since each
    // cancel may wait for its conversation's model.
    let cancels = stored
        .iter()
        .filter(|r| r.kind == CallKind::Tool)
        .filter(|r| is_outdated(settings, r.kind, &r.ext, &r.version))
        .map(|call| lose_dialogs(settings, parts, &call.task_id));
    futures::future::join_all(cancels).await;
    let ids = stored
        .into_iter()
        .filter(|r| r.kind == CallKind::Run && is_outdated(settings, r.kind, &r.ext, &r.version))
        .map(|r| r.task_id)
        .collect();
    abort_runs(settings, parts, ids).await;
}

/// The version an extension run of `ext` records: for a built-in, `builtin:` and the key of
/// the JavaScript build that runs ([`Settings::js_build`]), so switching to another generation of
/// PiDroid's own code outdates the built-ins' runs as a new version outdates an installed
/// extension's; else its active installed version. `None` when it has none.
fn current_run_version(settings: &Settings, ext: &str) -> Result<Option<String>, ExtError> {
    if crate::jsbuild::derived::current()
        .builtins
        .contains_key(ext)
    {
        let build = settings.js_build.read().unwrap_or_else(|e| e.into_inner());
        return Ok(Some(format!("builtin:{build}")));
    }
    Ok(settings
        .extensions
        .active()?
        .into_iter()
        .find(|v| v.name == ext)
        .map(|v| v.version))
}

/// Whether every extension that is on is loaded in the current runtime: extensions are not
/// skipped, the store is readable, and each active version this agent did not turn off is
/// known ([`Settings::known`]). Only then is a task without a definition one of a turned-off
/// extension, rather than one of an extension waiting for its re-test or not loaded this
/// time ([`Loaded::Unavailable`]), whose tasks must not be offered for stopping.
fn all_active_loaded(settings: &Settings) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    if settings.skip_extensions.load(SeqCst) || settings.extensions_unreadable.is_some() {
        return false;
    }
    let Ok(active) = settings.extensions.active() else {
        return false;
    };
    let off = settings
        .turned_off
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    active
        .iter()
        .filter(|v| !off.contains(&(v.name.clone(), v.version.clone())))
        .all(|v| settings.known.contains(&v.name))
}

/// Keeps the one `TasksBlocked` notice (plan 2a P21) in step with the runtime: counts the
/// tasks that cannot run because no definition takes their kind (runtime `blockedTasks`,
/// upstream `Harness.inspect`'s `missing_task`); with none dismisses any; with some and every
/// extension that is on loaded ([`all_active_loaded`]) updates or adds the one `{count}`, which
/// comes back after a dismissal only for more tasks ([`PolicyStore::sync_blocked_notice`]).
/// Called at the end of each boot, at the end of the re-test pass, and after
/// [`Agent::activate`] and [`Agent::deactivate`]. A boot owns `parts` (at start) or holds them for writing (a
/// restart); every other caller holds them for reading and holds [`Settings::activation`], so
/// two calls never both add one.
async fn refresh_blocked_notice(settings: &Settings, parts: &Parts) {
    let n = match parts
        .rt
        .call(MODULE, "blockedTasks", Message::json("[]"))
        .await
        .and_then(json_result)
    {
        Ok(out) => match serde_json::from_str::<u32>(&out) {
            Ok(n) => n,
            Err(e) => {
                log::error!(target: "pidroid::agent", "blockedTasks: {e}: {out}");
                return;
            }
        },
        Err(e) => {
            log::warn!(target: "pidroid::agent", "counting blocked tasks: {e}");
            return;
        }
    };
    // While an extension that is on is not loaded, its tasks are counted too: leave the notice.
    if n > 0 && !all_active_loaded(settings) {
        return;
    }
    if let Err(e) = settings.policy.sync_blocked_notice(n.into()) {
        log::error!(target: "pidroid::agent", "blocked-tasks notice: {e}");
    }
}

/// Loads each active extension version into `parts`' runtime, in install order (plan 2a Task 7):
/// checks its pin ([`ExtensionStore::verify`]), transpiles its files outside the runtime (P12),
/// then loads its generated `install:<name>@<version>` module and calls its `install` with the
/// manifest's capability declarations. A version that fails is turned off with an
/// `ExtensionFailed` notice ([`turn_off`]) and the others load; one the converter or the disk
/// could not serve this time ([`Loaded::Unavailable`]) is skipped and stays active. Returns `false` when the runtime
/// stopped (a limit, poisoned, or a load still unfinished after [`EXT_LOAD_TIMEOUT`], which
/// turns off the version loading): the runtime must be discarded, and [`note_trip`] decides
/// whom a limit trip turns off. Versions this agent turned off are skipped, and so are stale
/// ones ([`is_stale`]), which wait for the re-test pass ([`retest_pass`]).
///
/// Loads none, with one notice, when the store is unreadable (its sweep or `active` failed;
/// never a start failure) or after [`MAX_UNATTRIBUTED_TRIPS`].
async fn load_extensions(settings: &Settings, parts: &Parts) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    settings.known.set(Default::default());
    if settings.skip_extensions.load(SeqCst) {
        return true;
    }
    let active = match &settings.extensions_unreadable {
        Some(e) => Err(e.clone()),
        None => settings.extensions.all_active().map_err(|e| e.to_string()),
    };
    let active = match active {
        Ok(active) => active,
        Err(e) => {
            log::error!(target: "pidroid::agent", "extensions unreadable: {e}");
            extensions_skipped(settings, "unreadable");
            return true;
        }
    };
    for v in active {
        let key = (v.name.clone(), v.version.clone());
        if settings
            .turned_off
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&key)
        {
            continue;
        }
        // This build has a built-in of the name: only this extension is left off.
        if crate::ext::is_reserved_name(&v.name) {
            turn_off(settings, &v, &name_taken(&v.name));
            continue;
        }
        // Tested against other bundled packages: the re-test pass loads it once its tests
        // pass again (spec §7.7), never untested.
        if is_stale(settings, &v) {
            log::info!(target: "pidroid::agent", "{} {} waits for its re-test", v.name, v.version);
            continue;
        }
        match load_version(settings, parts, &v).await {
            Loaded::Ok { warning } => {
                if let Err(e) = record_warning(settings, &v, warning.as_ref()) {
                    log::error!(target: "pidroid::agent", "recording a load error: {e}");
                }
            }
            Loaded::Failed(reason) => turn_off(settings, &v, &reason),
            Loaded::Unavailable(reason) => {
                log::warn!(target: "pidroid::agent", "{} {} not loaded this time: {reason}", v.name, v.version);
            }
            // Not blamed on the version loading: whoever was on the stack is (`note_trip`).
            Loaded::Stopped(e) => {
                log::warn!(target: "pidroid::agent", "the runtime stopped while {} {} loaded: {e}", v.name, v.version);
                return false;
            }
            // A load that waits forever (a top-level await that never settles) is its own.
            Loaded::TimedOut => {
                log::warn!(target: "pidroid::agent", "{} {} did not finish loading", v.name, v.version);
                turn_off(settings, &v, TOO_MUCH_LOADING);
                return false;
            }
        }
    }
    // Only an extension that is off or gone loses its surfaces: one turned off here lost them in
    // `turn_off`, and one that is still on but did not load this time (waiting for its re-test, or
    // unavailable) keeps them for its next load. Its taps fail with a snackbar until then.
    let mut keep: std::collections::BTreeSet<String> = match settings.extensions.active() {
        Ok(active) => active.into_iter().map(|v| v.name).collect(),
        Err(e) => {
            log::error!(target: "pidroid::agent", "extensions unreadable: {e}");
            return true;
        }
    };
    keep.extend(crate::jsbuild::derived::current().builtins.keys().cloned());
    if let Err(e) = settings.surfaces.slots_keep_only(&keep) {
        log::error!(target: "pidroid::agent", "dropping slots of extensions that are off: {e}");
    }
    true
}

/// Removes every UI slot surface of extension `name` (it is off or gone).
fn clear_slots(settings: &Settings, name: &str) {
    if let Err(e) = settings.surfaces.slots_remove_ext(name) {
        log::error!(target: "pidroid::agent", "clearing the slots of {name}: {e}");
    }
}

/// Sets [`Settings::activating`] while it lives.
struct Activating<'a>(&'a std::sync::Mutex<Option<String>>);

impl<'a> Activating<'a> {
    fn set(slot: &'a std::sync::Mutex<Option<String>>, key: String) -> Self {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
        Self(slot)
    }
}

impl Drop for Activating<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// How one version's load ended ([`load_version`]).
enum Loaded {
    /// It loaded. `warning`: what the runtime ignores of it, for its author; Settings shows it
    /// as the version's load error.
    Ok { warning: Option<Warning> },
    /// It failed on its own: the reason for its load error and notice.
    Failed(String),
    /// Not loaded this time, through no fault of its own (the converter was busy, timed out or
    /// crashed; its files could not be read): it stays active and loads in the next runtime.
    Unavailable(String),
    /// The runtime stopped (a limit, or poisoned): it must be discarded.
    Stopped(RuntimeError),
    /// Still loading after [`EXT_LOAD_TIMEOUT`]: the runtime must be discarded.
    TimedOut,
}

/// Loads version `v` into `parts`' runtime: checks its pin ([`ExtensionStore::verify`]),
/// transpiles its files outside the runtime (P12), then loads its generated
/// `install:<name>@<version>` module and calls its `install` with the manifest's capability
/// declarations. [`EXT_LOAD_TIMEOUT`] covers it all (fix wave M1): a pin check and transpile
/// still running at it leave the version active but unloaded ([`Loaded::Unavailable`]; the
/// runtime is untouched), and the load gets what is left; only a cap hit while loading turns
/// the version off ([`TOO_MUCH_LOADING`]).
async fn load_version(settings: &Settings, parts: &Parts, v: &ExtensionVersion) -> Loaded {
    let start = Instant::now();
    let ext = settings.extensions.clone();
    let cache = settings.transpile.clone();
    let checked = v.clone();
    // The pin check and the transpile read files and may call the converter: off the
    // runtime's threads and outside its CPU slice.
    let preparing = tokio::task::spawn_blocking(move || {
        let snap = ext.verify(&checked).map_err(|e| match e {
            ExtError::PinMismatch { .. } => {
                log::warn!(target: "pidroid::agent", "{e}");
                Loaded::Failed("its files no longer match what you installed".into())
            }
            e => Loaded::Unavailable(format!("its files could not be read ({e})")),
        })?;
        if checked.bundled {
            return ext
                .builds()
                .load(&checked, &snap, &checked.manifest)
                .map_err(|e| Loaded::Unavailable(e.to_string()));
        }
        crate::ext::prepare(&snap, &checked.manifest, &cache).map_err(|e| match e {
            TranspileError::Refused(e) | TranspileError::FailedTwice(e) => {
                Loaded::Failed(failed_to_load(&e))
            }
            TranspileError::Unavailable { message, .. } => Loaded::Unavailable(message),
        })
    });
    let prepared = match tokio::time::timeout(settings.ext_load_timeout, preparing).await {
        Ok(Ok(Ok(p))) => p,
        Ok(Ok(Err(not))) => return not,
        Ok(Err(e)) => return Loaded::Failed(failed_to_load(&format!("preparing panicked: {e}"))),
        // A slow converter (a cold cache after an update) is transient, not the version's
        // fault: it stays active, unloaded, and the next start loads it.
        Err(_) => {
            return Loaded::Unavailable(
                "its files are still being prepared; it will load on the next start".into(),
            )
        }
    };
    let former = prepared.former_tool_names(&crate::jsbuild::derived::current().renamed_tools);
    let install = parts.modules.inner().add(prepared);
    let caps = serde_json::to_value(&v.manifest.capabilities).unwrap_or_else(|_| json!({}));
    let rt = parts.rt.clone();
    let source = match crate::runtime::ModuleSource::load(parts.modules.as_ref(), &install) {
        Ok(ModuleCode::Source(source)) => Ok(source),
        Ok(ModuleCode::Bytecode(_)) => Err(format!("{install} is not source")),
        Err(e) => Err(e),
    };
    let left = settings.ext_load_timeout.saturating_sub(start.elapsed());
    // Known from the moment its modules evaluate, so host calls made while it loads (its declared
    // `slots`) are attributed to it ([`KnownExtensions::check`]); forgotten again unless the
    // load succeeds. A name already known (another version of it is loaded) stays known.
    let newly_known = !settings.known.contains(&v.name);
    if newly_known {
        settings.known.insert(&v.name);
    }
    let loaded = tokio::time::timeout(left, async move {
        rt.load_module(
            &install,
            source.map_err(RuntimeError::Js)?,
            Trust::Untrusted,
        )
        .await?;
        rt.call(
            &install,
            "install",
            Message::json(json!([caps]).to_string()),
        )
        .await
    })
    .await;
    let outcome = match loaded {
        Ok(Ok(result)) => {
            // `installExtension`'s `{tools, providers, wraps?, warnings?}`.
            let installed = serde_json::from_str::<Value>(&result.json).unwrap_or_default();
            let list = |key: &str| {
                serde_json::from_value::<Vec<String>>(installed[key].clone()).unwrap_or_default()
            };
            let warnings = list("warnings");
            let renamed = renamed_tool_warning(&v.name, &former, &list("tools"));
            match settings.ext_tools.set(&v.name, &v.version, list("tools")) {
                Ok(()) => {
                    if settings.ext_tools.set_wraps(&v.name, list("wraps")) {
                        // The installed list shows them: have it published again.
                        settings.extensions.touch();
                    }
                    Loaded::Ok {
                        warning: Warning::of(&warnings, renamed.as_deref()),
                    }
                }
                Err(reason) => {
                    // Its install ran, so the runtime still offers its tools: take them out
                    // again, as a turn-off does.
                    let args = Message::json(json!([v.name]).to_string());
                    if let Err(e) = parts.rt.call(MODULE, "uninstallExtension", args).await {
                        log::warn!(target: "pidroid::agent", "uninstalling {}: {e}", v.name);
                    }
                    Loaded::Failed(failed_to_load(&reason))
                }
            }
        }
        // Code that ran before the error (timers it set) stays until the runtime restarts.
        Ok(Err(RuntimeError::Js(e))) => Loaded::Failed(if is_old_style(&e) {
            old_style_reason(&v.name)
        } else {
            failed_to_load(&e)
        }),
        Ok(Err(e)) => Loaded::Stopped(e),
        Err(_) => Loaded::TimedOut,
    };
    if newly_known && !matches!(outcome, Loaded::Ok { .. }) {
        settings.known.remove(&v.name);
    }
    outcome
}

/// Whether `error`, from loading or testing an installed version, says it was written for an
/// older PiDroid: the mark such a refusal starts with, or a `pidroid:` module without an export
/// the version imports (QuickJS's words). It passed its tests when it was installed, so the
/// module's exports have changed since.
fn is_old_style(error: &str) -> bool {
    error.contains(OLD_STYLE_MARK)
        || error
            .split_once("Could not find export '")
            .and_then(|(_, rest)| rest.split_once("' in module '"))
            .is_some_and(|(_, module)| module.starts_with("pidroid:"))
}

/// What to tell the user when `name`'s code names a built-in tool by a former name (`former`,
/// [`crate::ext::loader::Prepared::former_tool_names`]). A tool it defines itself under that
/// name (`own`) is its own business.
fn renamed_tool_warning(name: &str, former: &[(String, String)], own: &[String]) -> Option<String> {
    let (old, new): (Vec<_>, Vec<_>) = former
        .iter()
        .filter(|(old, _)| !own.iter().any(|t| t == old))
        .map(|(old, new)| (old.as_str(), new.as_str()))
        .unzip();
    if old.is_empty() {
        return None;
    }
    let (were, names) = match old.len() {
        1 => ("is now", "name"),
        _ => ("are now", "names"),
    };
    Some(format!(
        "{name} mentions {}, which {were} {}. Anything in it that looks for the old {names} \
         no longer matches. Ask the assistant to update it.",
        old.join(" and "),
        new.join(" and "),
    ))
}

/// What to tell the user about a version that loaded.
struct Warning {
    text: String,
    /// The runtime refused something the extension does; otherwise its code only looks out of
    /// date.
    stopped: bool,
}

impl Warning {
    /// The runtime's `refused` warnings, then `outdated`. Each part is cut on its own
    /// ([`ext_error_text`]), so a long one never cuts off the other.
    fn of(refused: &[String], outdated: Option<&str>) -> Option<Warning> {
        let stopped = !refused.is_empty();
        let parts: Vec<String> = stopped
            .then(|| ext_error_text(&refused.join(" ")))
            .into_iter()
            .chain(outdated.map(ext_error_text))
            .collect();
        (!parts.is_empty()).then(|| Warning {
            text: parts.join(" "),
            stopped,
        })
    }
}

/// Why installed extension `name`, written for an older PiDroid, is off.
pub(crate) fn old_style_reason(name: &str) -> String {
    format!("{name} was written for an older PiDroid. Ask the assistant to update it.")
}

/// Why an installed extension named like one of this build's built-ins stays off.
fn name_taken(name: &str) -> String {
    format!(
        "PiDroid now has its own extension called {name}, so yours is off. Its files and data are \
         kept. Ask the assistant to install it under another name."
    )
}

/// Whether `v`'s tests last passed against other bundled packages than these
/// ([`api_stamp`]), or it runs from a build it does not have ([`crate::ext::bundle`]): it is not
/// loaded until its tests pass again (spec §7.7).
fn is_stale(settings: &Settings, v: &ExtensionVersion) -> bool {
    let stamp = api_stamp();
    stamp.is_empty()
        || v.tests_stamp.as_deref() != Some(stamp.as_str())
        || v.bundled && !settings.extensions.builds().current(v)
}

/// The packages `v` lacks before it can be built ([`crate::ext::bundle::ExtBuilds::lacking`]); none when its files
/// cannot be read, which loading it then reports.
async fn lacking_packages(settings: &Settings, v: &ExtensionVersion) -> Vec<CheckedEntry> {
    let Some(packages) = settings.builds.packages.clone() else {
        return Vec::new();
    };
    let (ext, v) = (settings.extensions.clone(), v.clone());
    let looked = tokio::task::spawn_blocking(move || {
        let snap = ext.verify(&v).ok()?;
        Some(ext.builds().lacking(&packages, &v, &snap))
    })
    .await;
    looked.ok().flatten().unwrap_or_default()
}

/// Why a re-test ([`retest`]) did not pass.
enum NotPassed {
    /// The version's own fault (a failing case, its files no longer matching their pin): the
    /// reason for its load error and notice.
    Failed(String),
    /// Not its fault this time (the converter was busy, its files could not be read): it stays
    /// stale and is re-tested later.
    Unavailable(String),
}

/// Re-runs stale version `v`'s tests in the sandbox ([`ExtTests::run`]) after checking its pin
/// (the caller records a pass, [`record_passed`]). A failure's reason is `prefix: <case>:
/// <error>` (the first failing case) or `prefix: <error>`, cleaned as [`ext_error_text`]; for a
/// version written for an older PiDroid it is [`old_style_reason`].
///
/// A version that runs from a build and has none is built first and its build tested; the build is
/// returned, to be kept when the pass is recorded.
async fn retest(
    settings: &Settings,
    v: &ExtensionVersion,
    prefix: &str,
) -> Result<Option<Staged>, NotPassed> {
    let t0 = Instant::now();
    let ext = settings.extensions.clone();
    let checked = v.clone();
    let snap = tokio::task::spawn_blocking(move || ext.verify(&checked))
        .await
        .map_err(|e| NotPassed::Unavailable(format!("checking its files panicked: {e}")))?
        .map_err(|e| match e {
            ExtError::PinMismatch { .. } => {
                log::warn!(target: "pidroid::agent", "{e}");
                NotPassed::Failed("its files no longer match what you installed".into())
            }
            e => NotPassed::Unavailable(format!("its files could not be read ({e})")),
        })?;
    // Held while a version with packages is built again: an update or a restore left it without a build.
    let _awake =
        (v.bundled && !settings.extensions.builds().current(v)).then(|| settings.awake.hold());
    let (report, build) = if v.bundled {
        match run_built_tests(settings, v, snap).await {
            Ok((report, build)) => (report, build),
            Err(BuildFail::Version(e)) => {
                return Err(NotPassed::Failed(ext_error_text(&format!("{prefix}: {e}"))))
            }
            Err(BuildFail::Later(e)) => return Err(NotPassed::Unavailable(e)),
            Err(e @ BuildFail::Memory { .. }) => return Err(NotPassed::Unavailable(e.to_string())),
        }
    } else {
        (settings.tests.run(&snap).await, None)
    };
    let outcome = match report {
        Ok(report) if report.ok() => Ok(build),
        Ok(report) => Err(NotPassed::Failed(match report.failed.first() {
            Some((_, error)) if is_old_style(error) => old_style_reason(&v.name),
            Some((case, error)) => ext_error_text(&format!("{prefix}: {case}: {error}")),
            None => ext_error_text(&format!("{prefix}: no test passed")),
        })),
        Err(TestError::Failed(e)) => Err(NotPassed::Failed(if is_old_style(&e) {
            old_style_reason(&v.name)
        } else {
            ext_error_text(&format!("{prefix}: {e}"))
        })),
        // A converter that keeps crashing is not the version's fault (fix wave M4).
        Err(TestError::Unavailable(e) | TestError::ConverterFailed(e)) => {
            Err(NotPassed::Unavailable(e))
        }
    };
    let verdict = match &outcome {
        Ok(_) => "passed".to_string(),
        Err(NotPassed::Failed(r)) => format!("failed ({r})"),
        Err(NotPassed::Unavailable(r)) => format!("could not run ({r})"),
    };
    log::info!(target: "pidroid::agent", "re-test of {} {}: {verdict} in {:?}", v.name, v.version, t0.elapsed());
    outcome
}

/// The tests of `v`, which runs from a build and whose files are `snap`: those of the build it has, else of one made
/// now, which is returned. Making it and loading it are blocking work, outside the runtime.
async fn run_built_tests(
    settings: &Settings,
    v: &ExtensionVersion,
    snap: Snapshot,
) -> Result<(Result<TestReport, TestError>, Option<Staged>), BuildFail> {
    // Ends the build when this future is dropped.
    let stop = crate::jsbuild::packages::StopOnDrop::default();
    let (builds, deps, checked, stopped) = (
        settings.extensions.builds(),
        settings.builds.clone(),
        v.clone(),
        stop.flag(),
    );
    let (prepared, staged) = tokio::task::spawn_blocking(move || {
        let m = &checked.manifest;
        if builds.current(&checked) {
            return Ok::<_, BuildFail>((builds.load(&checked, &snap, m)?, None));
        }
        let staged = builds.make(&deps, &snap, m, &stopped)?;
        Ok((builds.load_staged(&staged, &snap, m)?, Some(staged)))
    })
    .await
    .map_err(|e| BuildFail::Later(format!("building it panicked: {e}")))??;
    Ok((settings.tests.run_built(prepared).await, staged))
}

/// Records that `v`'s tests passed against these bundled packages ([`api_stamp`]), keeping the `build` they ran on.
fn record_passed(
    settings: &Settings,
    v: &ExtensionVersion,
    build: Option<Staged>,
) -> Result<(), ExtError> {
    if let Some(build) = build {
        settings
            .extensions
            .builds()
            .keep(build, &v.name, &v.version)
            .map_err(|e| ExtError::Io(e.to_string()))?;
    }
    settings
        .extensions
        .set_tests_stamp(&v.name, &v.version, &api_stamp())
}

/// The hot load of [`Agent::activate`] and of the re-test pass ([`retest_pass`]): loads `v`
/// into the running runtime of `parts` (held until it is done, so no restart rebuilds the
/// runtime in between), with [`Settings::activating`] set so a limit trip while it loads is
/// blamed on it ([`note_trip`]). Once loaded, its name is known and its load error cleared;
/// with `make_active` it becomes the name's active version.
///
/// A version that fails on its own gets its load error and an `ExtensionFailed` notice: one
/// being made active stays inactive (the active version stays), and an already active one is
/// turned off ([`turn_off`]). One that could not load this time is left as it is.
async fn hot_load(
    settings: &Arc<Settings>,
    parts_lock: &Arc<RwLock<Parts>>,
    parts: tokio::sync::RwLockReadGuard<'_, Parts>,
    v: &ExtensionVersion,
    make_active: bool,
) -> Result<(), AgentError> {
    let (name, version) = (v.name.as_str(), v.version.as_str());
    let failed = |reason: &str| {
        AgentError::Extension(ExtError::Invalid(format!("{name} {version}: {reason}")))
    };
    // One rule with `note_trip`: an active version is turned off (it would load again in the
    // next runtime), any other one only gets its load error.
    let blame = |reason: &str| {
        if v.active {
            turn_off(settings, v, reason)
        } else {
            record_failure(settings, v, reason)
        }
    };
    let generation = parts.generation;
    // Cleared on every way out (an early `?` included), so no later trip is blamed on it.
    let _activating = Activating::set(&settings.activating, format!("{name}@{version}"));
    match load_version(settings, &parts, v).await {
        Loaded::Ok { warning } => {
            let stored = if make_active {
                settings
                    .extensions
                    .set_active(name, Some(version))
                    .map(|()| dismiss_old_style_notices(settings, name))
            } else {
                Ok(())
            }
            .and_then(|()| record_warning(settings, v, warning.as_ref()));
            drop(parts);
            stored.map_err(AgentError::from)
        }
        Loaded::Failed(reason) => {
            blame(&reason);
            Err(failed(&reason))
        }
        // Not the version's fault: no load error, and the active version stays.
        Loaded::Unavailable(reason) => Err(failed(&reason)),
        Loaded::Stopped(e) => {
            log::warn!(target: "pidroid::agent", "the runtime stopped while {name} {version} loaded: {e}");
            drop(parts);
            // `note_trip` blames whoever was on the stack: this version, or another
            // extension's code (a timer).
            restart(
                parts_lock.clone(),
                settings.clone(),
                generation,
                "activateExtension",
            )
            .await?;
            let now = settings
                .extensions
                .versions()?
                .into_iter()
                .find(|n| n.name == name && n.version == version)
                .and_then(|n| n.load_error);
            match now {
                Some(reason) if now != v.load_error => Err(failed(&reason)),
                _ => Err(AgentError::RuntimeRestarted),
            }
        }
        Loaded::TimedOut => {
            log::warn!(target: "pidroid::agent", "{name} {version} did not finish loading");
            blame(TOO_MUCH_LOADING);
            drop(parts);
            restart(
                parts_lock.clone(),
                settings.clone(),
                generation,
                "activateExtension",
            )
            .await?;
            Err(failed(TOO_MUCH_LOADING))
        }
    }
}

/// The re-test pass [`Agent::start`] spawns once its first runtime is up (spec §7.7): each
/// active version that is stale ([`is_stale`]; [`load_extensions`] skipped it), in install
/// order, is re-tested ([`retest`]; outside [`Settings::activation`], which is taken only to check
/// the row again and act on the result). One that passes is loaded
/// hot ([`hot_load`]); one that fails is turned off with an `ExtensionFailed` notice; one that
/// could not be tested stays active, stale and unloaded until the next start's pass (or until
/// it is turned on again), with the load error [`RETEST_UNAVAILABLE`] and no notice. Holds the
/// agent only weakly between versions; [`Agent::close`] and its drop abort it, and a version
/// interrupted mid-test keeps its old stamp, so it is never loaded untested.
async fn retest_pass(settings: Weak<Settings>, parts: Weak<RwLock<Parts>>) {
    let Some(stale) = settings.upgrade().and_then(|s| {
        if s.extensions_unreadable.is_some() {
            return None;
        }
        let active = s.extensions.active().ok()?;
        Some(
            active
                .into_iter()
                .filter(|v| is_stale(&s, v))
                .collect::<Vec<_>>(),
        )
    }) else {
        return;
    };
    for v in stale {
        let Some(settings) = settings.upgrade() else {
            return;
        };
        if still_due(&settings, &v).is_none() {
            continue;
        }
        // Run without `activation`, so turning an extension on or off never waits for a
        // sandbox run; the row is checked again under the lock (a run may then be wasted).
        let outcome = retest(&settings, &v, RETEST_FAILED).await;
        let _one = settings.activation.lock().await;
        let Some(v) = still_due(&settings, &v) else {
            log::info!(target: "pidroid::agent", "{} {} changed during its re-test; result dropped", v.name, v.version);
            continue;
        };
        match outcome {
            Ok(build) => {
                let Some(parts) = parts.upgrade() else {
                    return;
                };
                // The stamp is written under the parts, so a restart either loads the version
                // (stamped) or runs before it is stamped, never both this and `hot_load`.
                let held = parts.read().await;
                // A restart while the parts were awaited may have skipped extensions or
                // turned this one off.
                let Some(v) = still_due(&settings, &v) else {
                    continue;
                };
                if let Err(e) = record_passed(&settings, &v, build) {
                    log::error!(target: "pidroid::agent", "recording the re-test of {} {}: {e}", v.name, v.version);
                    continue;
                }
                if let Err(e) = hot_load(&settings, &parts, held, &v, false).await {
                    log::warn!(target: "pidroid::agent", "loading {} {} after its re-test: {e}", v.name, v.version);
                }
            }
            Err(NotPassed::Failed(reason)) => turn_off(&settings, &v, &reason),
            // Settings shows why it is not loaded (no notice: not its fault).
            Err(NotPassed::Unavailable(reason)) => {
                log::warn!(target: "pidroid::agent", "{} {} stays unloaded until its tests can run: {reason}", v.name, v.version);
                let what = if lacking_packages(&settings, &v).await.is_empty() {
                    RETEST_UNAVAILABLE
                } else {
                    RETEST_LACKS_PACKAGES
                };
                let error = ext_error_text(&format!("{what} ({reason})"));
                if let Err(e) =
                    settings
                        .extensions
                        .set_load_error(&v.name, &v.version, Some(&error))
                {
                    log::error!(target: "pidroid::agent", "recording the load error of {} {}: {e}", v.name, v.version);
                }
            }
        }
    }
    // Every version is loaded or off now: count the tasks left without a definition.
    let (Some(settings), Some(parts)) = (settings.upgrade(), parts.upgrade()) else {
        return;
    };
    let _one = settings.activation.lock().await;
    let parts = parts.read().await;
    // Versions the pass turned off end their runs.
    abort_outdated_runs(&settings, &parts).await;
    // An answer the last process stored can wait for an extension this pass loaded.
    deliver_dialogs(&settings, &parts, &deliverable_dialogs(&settings), false).await;
    refresh_blocked_notice(&settings, &parts).await;
}

/// `v` as the store has it now, if the re-test pass should still handle it: active, stale, not
/// turned off by this agent, and extensions not skipped.
fn still_due(settings: &Settings, v: &ExtensionVersion) -> Option<ExtensionVersion> {
    if settings
        .skip_extensions
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return None;
    }
    let off = settings
        .turned_off
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&(v.name.clone(), v.version.clone()));
    if off {
        return None;
    }
    settings
        .extensions
        .active()
        .ok()?
        .into_iter()
        .find(|a| a.name == v.name && a.version == v.version)
        .filter(|v| is_stale(settings, v))
}

/// After a runtime of `parts` stopped: when it hit a limit with an installed extension's code
/// on the stack ([`AgentRuntime::limit_culprit`]), turns that version off (if it is active);
/// otherwise, when the runtime had extensions loaded, counts an unattributed trip, and after
/// [`MAX_UNATTRIBUTED_TRIPS`] in a row (no successful call between) builds runtimes without
/// extensions until the agent starts again, with one notice. A `Poisoned` runtime that hit no
/// limit is never blamed on anyone; `at_load` counts it as unattributed, so a boot that keeps
/// failing to load still ends.
fn note_trip(settings: &Settings, parts: &Parts, at_load: bool, noticed: &str) {
    use std::sync::atomic::Ordering::SeqCst;
    let limit = parts.rt.limit_stats();
    if let Some(stats) = limit.filter(|_| !parts.limit_recorded.swap(true, SeqCst)) {
        let cap = parts.rt.limits().heap_bytes;
        crate::limit_log::record(settings.data_dir.root(), stats, cap, noticed);
    }
    let culprit = match parts.rt.limit_culprit() {
        Some(culprit) => culprit,
        None if at_load => None,
        None => return,
    };
    if let Some(key) = culprit {
        // A version `Agent::activate` was loading is not active yet: only it is blamed, and
        // the active version stays. One the re-test pass was loading is active: it goes off.
        let activating = settings
            .activating
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if activating.as_deref() == Some(key.as_str()) {
            let versions = settings.extensions.versions().unwrap_or_default();
            if let Some(v) = versions
                .iter()
                .find(|v| format!("{}@{}", v.name, v.version) == key)
            {
                log::warn!(target: "pidroid::agent", "{key} was loading when the runtime hit a limit");
                // An active one (loaded by the re-test pass) would load again in the rebuild.
                if v.active {
                    turn_off(settings, v, TOO_MUCH_LOADING);
                } else {
                    record_failure(settings, v, TOO_MUCH_LOADING);
                }
                return;
            }
        }
        let active = settings.extensions.active().unwrap_or_default();
        if let Some(v) = active
            .iter()
            .find(|v| format!("{}@{}", v.name, v.version) == key)
        {
            log::warn!(target: "pidroid::agent", "{key} was running when the runtime hit a limit");
            turn_off(
                settings,
                v,
                if at_load {
                    TOO_MUCH_LOADING
                } else {
                    TOO_MUCH_RUNNING
                },
            );
            return;
        }
    }
    if parts.modules.inner().is_empty() {
        return;
    }
    let n = settings.unattributed_trips.fetch_add(1, SeqCst) + 1;
    log::warn!(target: "pidroid::agent", "unattributed limit trip {n} with extensions loaded");
    if n >= MAX_UNATTRIBUTED_TRIPS {
        settings.skip_extensions.store(true, SeqCst);
        extensions_skipped(settings, "restarts");
    }
}

/// Adds the notice that extensions were not loaded (`cause`: `unreadable` or `restarts`), once
/// per agent.
fn extensions_skipped(settings: &Settings, cause: &str) {
    if settings
        .extensions_skipped_noticed
        .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    if let Err(e) = settings
        .policy
        .add_notice(NoticeKind::ExtensionFailed, json!({ "skipped": cause }))
    {
        log::error!(target: "pidroid::agent", "extension notice: {e}");
    }
}

/// `it failed to load: <e>`, `e` without a leading `Error: `, as [`ext_error_text`].
fn failed_to_load(e: &str) -> String {
    format!(
        "it failed to load: {}",
        ext_error_text(e.strip_prefix("Error: ").unwrap_or(e))
    )
}

/// An extension's own text (a load error, a test's name or error) for a card or notice: cut to
/// [`EXT_ERROR_CHARS`] characters, line breaks and tabs as spaces, card-unsafe characters
/// replaced.
pub(crate) fn ext_error_text(e: &str) -> String {
    e.chars()
        .take(EXT_ERROR_CHARS)
        .map(|c| match c {
            '\n' | '\t' => ' ',
            c if crate::broker::capability::card_unsafe(c) => '\u{FFFD}',
            c => c,
        })
        .collect()
}

/// Turns version `v` off after a failed load: its load error (shown in Settings) is `reason`,
/// its name has no active version, and the Inbox gets `ExtensionFailed`.
fn turn_off(settings: &Settings, v: &ExtensionVersion, reason: &str) {
    log::warn!(target: "pidroid::agent", "turning off {} {}: {reason}", v.name, v.version);
    settings
        .turned_off
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((v.name.clone(), v.version.clone()));
    settings.ext_tools.release(&v.name);
    clear_slots(settings, &v.name);
    if let Err(e) = settings.extensions.set_active(&v.name, None) {
        log::error!(target: "pidroid::agent", "turning off {} {}: {e}", v.name, v.version);
    }
    // Its providers' routes and keys go from egress now; the runtime is told before its next use.
    if let Err(e) = agent_secrets(settings).refresh() {
        log::error!(target: "pidroid::agent", "reloading secrets after turning off {}: {e}", v.name);
    }
    settings
        .providers_dirty
        .store(true, std::sync::atomic::Ordering::SeqCst);
    record_failure(settings, v, reason);
}

/// Records a failed load of `v`: its load error (shown in Settings) is `reason`, and the Inbox
/// gets `ExtensionFailed`. Whether it is active is left as it is (a hot activation's failure
/// keeps the previous version active).
fn record_failure(settings: &Settings, v: &ExtensionVersion, reason: &str) {
    if let Err(e) = settings
        .extensions
        .set_load_error(&v.name, &v.version, Some(reason))
    {
        log::error!(target: "pidroid::agent", "recording the load error of {} {}: {e}", v.name, v.version);
    }
    let mut detail = json!({"name": v.name, "version": v.version, "reason": reason});
    // The reason says it all: the Inbox shows it alone.
    if reason == old_style_reason(&v.name) {
        detail["oldStyle"] = true.into();
        // One such notice per extension, however often it is tried.
        dismiss_old_style_notices(settings, &v.name);
    }
    if let Err(e) = settings
        .policy
        .add_notice(NoticeKind::ExtensionFailed, detail)
    {
        log::error!(target: "pidroid::agent", "extension notice: {e}");
    }
}

fn dismiss_old_style_notices(settings: &Settings, name: &str) {
    if let Err(e) = settings.policy.dismiss_old_style_notices(name) {
        log::error!(target: "pidroid::agent", "dismissing the notices of {name}: {e}");
    }
}

/// Records what a load of `v` ignored of it as its load error (`None`: nothing, which clears
/// one). A warning the version did not carry yet also goes to the Inbox, so it is seen without
/// opening Settings, once.
fn record_warning(
    settings: &Settings,
    v: &ExtensionVersion,
    warning: Option<&Warning>,
) -> Result<(), ExtError> {
    let text = warning.map(|w| w.text.as_str());
    if v.load_error.as_deref() == text {
        return Ok(());
    }
    settings
        .extensions
        .set_load_error(&v.name, &v.version, text)?;
    if let Some(w) = warning {
        let kind = if w.stopped { "stopped" } else { "outdated" };
        let detail = json!({"name": v.name, "version": v.version, "reason": w.text, kind: true});
        if let Err(e) = settings
            .policy
            .add_notice(NoticeKind::ExtensionFailed, detail)
        {
            log::error!(target: "pidroid::agent", "extension notice: {e}");
        }
    }
    Ok(())
}

/// Why [`Agent::stop_blocked_tasks`] refused.
pub const STILL_LOADING: &str = "An extension is still loading; try again shortly";

/// `provider`, `model_id` and `thinking_level` as the runtime gets them, once [`check_choice`]
/// passes.
fn checked(
    provider: &str,
    model_id: &str,
    thinking_level: &str,
) -> Result<AgentChoice, AgentError> {
    check_choice(provider, model_id, thinking_level)
        .map_err(|e| AgentError::BadResult(format!("invalid: {e}")))?;
    Ok(AgentChoice {
        provider: provider.to_owned(),
        model_id: model_id.to_owned(),
        thinking_level: thinking_level.to_owned(),
    })
}

/// The runtime's applied `{provider, modelId, thinkingLevel}`, checked as the UI's input is.
fn applied(export: &str, v: Value) -> Result<AgentChoice, AgentError> {
    match serde_json::from_value::<AgentChoice>(v.clone()) {
        Ok(c) if check_choice(&c.provider, &c.model_id, &c.thinking_level).is_ok() => Ok(c),
        _ => Err(AgentError::BadResult(format!("{export}: {v}"))),
    }
}

/// Refuses a conversation id that is not decimal (a Durable conversation id), before it reaches
/// the runtime.
fn check_conversation_id(id: Option<&str>) -> Result<(), AgentError> {
    match id {
        Some(id) if !valid_conversation_id(id) => Err(AgentError::BadResult(format!(
            "BadHandle: conversation id {:?} is not a decimal conversation id",
            id.chars().take(64).collect::<String>()
        ))),
        _ => Ok(()),
    }
}

/// Host function `wake_changed` `{active, at, waitingOnUser, suspendable}` -> `{}`: the
/// runtime's report of each Durable `onWake` and each re-check of whether it waits only on the
/// user ([`WakeState`]), published to [`Agent::wake_state`].
fn wake_changed_fn(wake: Arc<watch::Sender<WakeState>>) -> HostFn {
    json_host_fn(move |json: String| {
        let wake = wake.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad wake_changed arguments: {e}"))?;
            let state = WakeState::from_js(&v)
                .ok_or("BadHandle: wake_changed needs {active: bool, at: number | null, waitingOnUser?: bool, suspendable?: bool}")?;
            wake.send_replace(state);
            Ok("{}".to_string())
        }
    })
}

/// Host function `ui_conversation` `{conversationId, before, entries?, live}` -> `{}`: the
/// runtime's view of the selected conversation, parsed strictly and capped ([`UiPush::parse`]),
/// published to [`Agent::ui_window`]. A push without `entries` keeps the previous push's
/// `before` and `entries` when that push showed the same conversation. A refused push changes
/// nothing. The model's provider gets its display name from Rust's providers (`customs`, the
/// extension providers and the built-in table), never from the runtime.
fn ui_conversation_fn(
    window: Arc<watch::Sender<Option<Arc<UiPush>>>>,
    customs: Arc<std::sync::RwLock<Vec<CustomProvider>>>,
    extensions: Arc<ExtensionStore>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let window = window.clone();
        let customs = customs.clone();
        let extensions = extensions.clone();
        async move {
            let mut push = UiPush::parse(&json)?;
            if let Some(agent) = push.live.agent.as_mut() {
                let customs = customs.read().unwrap_or_else(|e| e.into_inner()).clone();
                agent.provider_name =
                    Registry::new(customs, current_ext_providers(&extensions), Vec::new())
                        .name(&agent.provider);
            }
            window.send_modify(|last| {
                // A live-only push keeps the window of the push before it, so a window not yet
                // forwarded is never lost to the live state that follows it.
                if push.entries.is_none() {
                    if let Some(prev) = last.as_ref().filter(|p| {
                        p.entries.is_some() && p.conversation_id == push.conversation_id
                    }) {
                        push.before = prev.before.clone();
                        push.entries = prev.entries.clone();
                        push.stale = prev.stale.clone();
                    }
                }
                *last = Some(Arc::new(push));
            });
            Ok("{}".to_string())
        }
    })
}

/// Host function `ui_conversations` `{items: [{id, title, createdMs, updatedMs, pinned,
/// archived?}]}` -> `{}`: the conversation list (conversation-meta's session document), parsed strictly, cleaned
/// and sorted ([`parse_conversations`]), published to
/// [`Agent::watch_conversations`]. A refused push changes nothing.
fn ui_conversations_fn(list: Arc<watch::Sender<Option<Arc<Vec<UiConversationMeta>>>>>) -> HostFn {
    json_host_fn(move |json: String| {
        let list = list.clone();
        async move {
            let rows = parse_conversations(&json)?;
            list.send_replace(Some(Arc::new(rows)));
            Ok("{}".to_string())
        }
    })
}

/// Why a run ended that gets a `RunFailed` notice (`pi.live.runFailure.reason`).
const RETRYABLE_REASONS: [&str; 3] = ["interrupted", "restart_limit", "faulted"];

/// Host function `run_failed` `{conversationId, taskId, reason, label?}` -> `{title?, text?}`: the
/// runtime saw conversation `conversationId`'s run end without an answer (task `taskId`, `reason`
/// one of [`RETRYABLE_REASONS`], or one of [`scheduled_body`]'s for the scheduled action
/// `label`). Adds a
/// `RunFailed` notice once per failed run (`taskId`); it replaces the conversation's open one
/// ([`PolicyStore::add_run_failed_notice`]). For a scheduled action's notice this call added, answers
/// with its title and text, which the runtime posts as a notification. `conversationId` must be in
/// the conversation list last pushed (`ui_conversations`). Only these checked values are stored,
/// and the card's text is Rust's (F5: no free runtime text reaches it, the label cleaned).
fn run_failed_fn(
    policy: Arc<PolicyStore>,
    list: Arc<watch::Sender<Option<Arc<Vec<UiConversationMeta>>>>>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let policy = policy.clone();
        let list = list.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad run_failed arguments: {e}"))?;
            let conversation = v["conversationId"]
                .as_str()
                .filter(|id| valid_conversation_id(id))
                .ok_or("BadHandle: run_failed needs a decimal conversationId")?;
            let listed = list
                .borrow()
                .as_ref()
                .is_some_and(|rows| rows.iter().any(|r| r.id == conversation));
            if !listed {
                return Err("NotFound: run_failed names an unlisted conversation".to_string());
            }
            let task = v["taskId"]
                .as_str()
                .filter(|id| {
                    (1..=64).contains(&id.len())
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                })
                .ok_or("BadHandle: run_failed needs a taskId of 1 to 64 [A-Za-z0-9_-]")?;
            let reason = v["reason"]
                .as_str()
                .filter(|r| RETRYABLE_REASONS.contains(r) || scheduled_body(r).is_some())
                .ok_or(
                    "BadHandle: run_failed reason is interrupted, restart_limit, faulted, \
                     no_provider, model_unavailable or offline",
                )?;
            let scheduled = scheduled_body(reason).is_some();
            let mut detail =
                json!({"conversationId": conversation, "taskId": task, "reason": reason});
            if scheduled {
                let label = v["label"]
                    .as_str()
                    .ok_or("BadHandle: run_failed needs a scheduled action's label")?;
                detail["label"] = crate::device::kinds::card_text(label).into();
            }
            let added = policy
                .add_run_failed_notice(conversation, task, detail.clone())
                .map_err(|e| format!("SqlError: {e}"))?;
            if added.is_none() || !scheduled {
                return Ok("{}".to_string());
            }
            let (title, text) = crate::ui::inbox::notice_text(&Notice {
                id: 0,
                at_ms: 0,
                kind: NoticeKind::RunFailed,
                detail,
            });
            Ok(json!({"title": title, "text": text}).to_string())
        }
    })
}

/// Host function `ext_faulted` `{extension, taskId}` -> `{}` (plan 2a P20; spec §7.10 step
/// 5): a task of extension `extension` was stopped for repeated faults (Durable's
/// `task_faulted`/`task_interrupted` report with `restart_limit`). The name is the runtime's,
/// so it is kept only when it is an installed extension with an active version (`NotFound`
/// otherwise); built-ins are never in the store. Adds an `ExtensionFaulted` notice
/// (`{name, version, taskId}`, all checked) at most once a day per version, so any JS calling
/// this cannot flood the Inbox; the Inbox offers to turn the extension off.
fn ext_faulted_fn(
    policy: Arc<PolicyStore>,
    store: Arc<ExtensionStore>,
    clock: Arc<dyn Clock>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let policy = policy.clone();
        let store = store.clone();
        let day = crate::broker::local_day(&*clock);
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ext_faulted arguments: {e}"))?;
            let name = v["extension"]
                .as_str()
                .ok_or("BadHandle: ext_faulted needs an extension name")?;
            let task = v["taskId"]
                .as_str()
                .filter(|id| {
                    (1..=64).contains(&id.len())
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                })
                .ok_or("BadHandle: ext_faulted needs a taskId of 1 to 64 [A-Za-z0-9_-]")?;
            let active = store.active().map_err(|e| format!("SqlError: {e}"))?;
            let Some(version) = active.iter().find(|a| a.name == name) else {
                return Err("NotFound: ext_faulted names no installed active extension".into());
            };
            let detail = json!({"name": version.name, "version": version.version, "taskId": task});
            policy
                .add_notice_once_per_day(
                    NoticeKind::ExtensionFaulted,
                    &format!("{}@{}", version.name, version.version),
                    &day,
                    detail,
                )
                .map_err(|e| format!("SqlError: {e}"))?;
            Ok("{}".to_string())
        }
    })
}

/// Host function `user_instructions_get` `{}` -> `{text}`: the user's standing instructions
/// (`<data>/config/instructions.md`, `""` when absent; [`crate::datadir::read_instructions`]),
/// read on every request by the `user-instructions` built-in's section. Read-only: there is
/// no host function that writes them, and no VFS path reaches `config/` (F1). Only the trusted
/// Settings page changes them ([`crate::app::App::set_instructions`]). Any other fields are
/// ignored (`ext`, `call`).
fn user_instructions_get_fn(root: PathBuf) -> HostFn {
    json_host_fn(move |json: String| {
        let root = root.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad user_instructions_get arguments: {e}"))?;
            if !v.is_object() {
                return Err("BadHandle: user_instructions_get takes an object".to_string());
            }
            let text =
                tokio::task::spawn_blocking(move || crate::datadir::read_instructions(&root))
                    .await
                    .map_err(|e| format!("BadHandle: user_instructions_get panicked: {e}"))?
                    .map_err(|e| format!("BadHandle: the instructions are unreadable: {e}"))?;
            Ok(json!({ "text": text }).to_string())
        }
    })
}

/// Arguments of `surface_update`; a wrong-typed `ext` or `call` counts as absent.
#[derive(serde::Deserialize)]
struct SurfaceUpdateArgs {
    #[serde(rename = "surfaceId")]
    surface_id: String,
    path: String,
    /// Required; `null` is a value (it removes an object's key).
    #[serde(default, deserialize_with = "crate::host_args::present")]
    value: Option<Value>,
    #[serde(default, rename = "conversationId")]
    conversation_id: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
}

/// Host function `surface_update` `{ext, call?, conversationId?, surfaceId, path, value}` ->
/// `{updated}`, called by `pidroid:surface`: refuses an `ext` that is neither a built-in nor a
/// loaded extension (`BadHandle: unknown extension <ext>`), authorizes `surface:write` for
/// extension `ext` (audit) and tool call `call` ([`Broker::ask`]: a live call's request that
/// needs the user asks on its card and waits), then sets `value` at JSON Pointer `path` in the data of
/// every surface pinned from A2UI surface `surfaceId` (and from conversation `conversationId`,
/// when given; F12), all or nothing ([`SurfaceStore::update_data`]). `updated` counts them; 0
/// when none matches. A bad id or pointer is `invalid`; a value over 64 KiB, or a surface that
/// would pass its pin cap, `LimitExceeded`. It can change only pinned data: pinning,
/// components and unpinning stay the user's.
///
/// Without `conversationId` every pin with the key changes: Rust has no map from a tool call
/// (`call`) to its conversation yet, so it cannot scope by the caller itself (left for Task 16,
/// which frames actions per conversation).
fn surface_update_fn(
    broker: Arc<Broker>,
    known: KnownExtensions,
    surfaces: Arc<SurfaceStore>,
    clock: Arc<dyn Clock>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let (broker, surfaces, clock) = (broker.clone(), surfaces.clone(), clock.clone());
        let known = known.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad surface_update arguments: {e}"))?;
            let mut args: SurfaceUpdateArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad surface_update arguments: {e}"))?;
            let value = args
                .value
                .take()
                .ok_or("invalid: surface_update needs a value")?;
            let req = crate::broker::Request::surface();
            let ext = known.check(args.ext.as_deref())?;
            // A live call's request that needs the user asks on its card and waits; an abort
            // (its `abortId`) cancels the card, so the update never runs.
            let abort = v.get("abortId").and_then(Value::as_str);
            broker
                .ask_until(&req, Some(ext), args.call.as_deref(), None, abort)
                .await
                .map_err(|e| e.to_string())?;
            let now_ms = clock.now_ms();
            // SQLite work off the runtime's async threads, like the other storage calls.
            tokio::task::spawn_blocking(move || {
                surface_update(&surfaces, now_ms, &args, value).map(|v| v.to_string())
            })
            .await
            .map_err(|e| format!("SqlError: surface_update panicked: {e}"))?
        }
    })
}

/// Arguments of `surface_apply`; a wrong-typed `ext` or `call` counts as absent.
#[derive(serde::Deserialize)]
struct SurfaceApplyArgs {
    #[serde(rename = "conversationId")]
    conversation_id: String,
    messages: Vec<Value>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
}

/// Host function `surface_apply` `{ext, call?, conversationId, messages}` -> `{updated}`,
/// called by `pidroid:surface` `apply()` for the a2ui built-in's `render_ui`, which updates a
/// surface in place (Task 4, owner decision 2): applies the call's A2UI v1.0 messages to the
/// surfaces pinned from conversation `conversationId` ([`SurfaceStore::apply_messages`]),
/// all or nothing. `updated` counts the pins that changed.
///
/// It is meant for the a2ui built-in, under the lease of its own tool or of `codemode` (a
/// script's renders): any other `ext` is
/// `CapabilityDenied: surface_apply is only for the a2ui built-in` (P7; extensions keep
/// `update()`, data only). That check is advisory, not a boundary: `ext` is the name JS
/// reports ([`KnownExtensions::check`] only checks that it is known), so a compromised
/// runtime can name `a2ui` (spec §9 accepts that for integrity controls). The boundary is
/// `surface:write` and the per-pin checks below.
///
/// `messages` over [`MAX_APPLY_BYTES`] of JSON is `LimitExceeded`, refused before any check.
/// It authorizes `surface:write` as `surface_update` does ([`Broker::ask_until`] for the
/// call), so a deny reaches `render_ui`'s result text and never stops the UI in the chat (P8).
/// A bad message, key or pointer is `invalid`; a pin that would pass its cap,
/// `LimitExceeded`.
fn surface_apply_fn(
    broker: Arc<Broker>,
    known: KnownExtensions,
    tools: ExtTools,
    surfaces: Arc<SurfaceStore>,
    clock: Arc<dyn Clock>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let (broker, surfaces, clock) = (broker.clone(), surfaces.clone(), clock.clone());
        let (known, tools) = (known.clone(), tools.clone());
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad surface_apply arguments: {e}"))?;
            let args: SurfaceApplyArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad surface_apply arguments: {e}"))?;
            // A script's renders reach the pins when the script ends, so a2ui makes that call under the
            // `codemode` call's lease, which [`attributed_ext`] would give to the codemode built-in.
            let from_script = args.ext.as_deref() == Some("a2ui")
                && args
                    .call
                    .as_deref()
                    .and_then(|token| broker.lease_tool(token))
                    .as_deref()
                    == Some("codemode");
            let ext = if from_script {
                "a2ui".to_owned()
            } else {
                attributed_ext(
                    &broker,
                    &tools,
                    &known,
                    args.call.as_deref(),
                    args.ext.as_deref(),
                )?
            };
            if ext != "a2ui" {
                return Err("CapabilityDenied: surface_apply is only for the a2ui built-in".into());
            }
            let size = serde_json::to_string(&args.messages)
                .map_err(|e| format!("invalid: {e}"))?
                .len();
            if size > MAX_APPLY_BYTES {
                return Err(format!(
                    "LimitExceeded: {size} bytes of messages; one call carries at most {MAX_APPLY_BYTES}"
                ));
            }
            let req = crate::broker::Request::surface();
            let abort = v.get("abortId").and_then(Value::as_str);
            broker
                .ask_until(&req, Some(&ext), args.call.as_deref(), None, abort)
                .await
                .map_err(|e| e.to_string())?;
            let now_ms = clock.now_ms();
            tokio::task::spawn_blocking(move || {
                surfaces
                    .apply_messages(&args.conversation_id, &args.messages, now_ms)
                    .map(|updated| json!({ "updated": updated }).to_string())
                    .map_err(surface_error)
            })
            .await
            .map_err(|e| format!("SqlError: surface_apply panicked: {e}"))?
        }
    })
}

/// The caller attribution of `ext_propose` and `ext_edit`.
fn proposal_caller(settings: &Settings) -> crate::ext::proposal::Caller {
    crate::ext::proposal::Caller {
        broker: settings.broker.clone(),
        tools: settings.ext_tools.clone(),
        known: settings.known.clone(),
    }
}

/// Arguments of `ext_runtime_tools`: `{ext, tools}` when the runtime installed an extension of
/// its own (`installRuntimeExtension`), `{ext, released: true}` when it uninstalled it.
#[derive(serde::Deserialize)]
struct RuntimeToolsArgs {
    ext: String,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    released: bool,
}

/// Host function `ext_runtime_tools`: records the tools of an extension the runtime makes
/// itself (the `mcp-http` built-in's servers), which no install module reports, in
/// [`ExtTools`]. The name of a built-in is refused: a built-in's tools are the build's.
fn ext_runtime_tools_fn(tools: ExtTools) -> HostFn {
    json_host_fn(move |json: String| {
        let tools = tools.clone();
        async move {
            let args: RuntimeToolsArgs = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ext_runtime_tools arguments: {e}"))?;
            if crate::jsbuild::derived::current()
                .builtins
                .contains_key(&args.ext)
            {
                return Err(format!("invalid: {} is a built-in", args.ext));
            }
            if args.released {
                tools.release(&args.ext);
            } else {
                tools.set(&args.ext, "", args.tools)?;
            }
            Ok("{}".to_string())
        }
    })
}

/// A slot surface as `pidroid:ui`'s `setSlot` and an extension's `slots` send it.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SlotSurfaceArg {
    components: Value,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default, rename = "catalogId")]
    catalog_id: Option<String>,
}

/// Arguments of `ui_slots_declare`; a wrong-typed `ext` counts as absent.
#[derive(serde::Deserialize)]
struct UiSlotsDeclareArgs {
    slots: Vec<SlotDeclarationArg>,
    #[serde(default)]
    remove: Vec<SlotKeyArg>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
}

#[derive(serde::Deserialize)]
struct SlotDeclarationArg {
    slot: String,
    key: String,
    surface: SlotSurfaceArg,
    #[serde(default)]
    order: Option<i64>,
}

#[derive(serde::Deserialize)]
struct SlotKeyArg {
    slot: String,
    key: String,
}

impl SlotSurfaceArg {
    /// The surface to hold, with the catalog and data model it defaults to.
    fn into_surface(self) -> crate::ui_slots::SlotSurfaceIn {
        crate::ui_slots::SlotSurfaceIn {
            catalog_id: self
                .catalog_id
                .unwrap_or_else(|| crate::ui_slots::PIDROID_APP_CATALOG.to_string()),
            components: self.components,
            data: self.data.unwrap_or_else(|| json!({})),
        }
    }
}

/// Host function `ui_slots_declare` `{ext, slots: [{slot, key, surface, order?}], remove:
/// [{slot, key}]}` -> `null`, called when an extension is installed, with the surfaces its
/// object declares (`slots`) and those its version before declared that it does not: all in the
/// global scope, all or nothing ([`SurfaceStore::slots_declare`]). Attributed and authorized as
/// [`ui_slot_set_fn`] is with no call.
fn ui_slots_declare_fn(
    broker: Arc<Broker>,
    known: KnownExtensions,
    tools: ExtTools,
    surfaces: Arc<SurfaceStore>,
    clock: Arc<dyn Clock>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let (broker, surfaces, clock) = (broker.clone(), surfaces.clone(), clock.clone());
        let (known, tools) = (known.clone(), tools.clone());
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_slots_declare arguments: {e}"))?;
            let args: UiSlotsDeclareArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad ui_slots_declare arguments: {e}"))?;
            let slot_name = |s: &str| {
                s.parse::<crate::ui_slots::SlotName>()
                    .map_err(|e| format!("invalid: {e}"))
            };
            let slots = args
                .slots
                .into_iter()
                .map(|d| {
                    Ok(crate::ui_slots::SlotDecl {
                        slot: slot_name(&d.slot)?,
                        key: d.key,
                        entry: d.surface.into_surface(),
                        ord: d.order.unwrap_or(0),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let remove = args
                .remove
                .into_iter()
                .map(|r| Ok((slot_name(&r.slot)?, r.key)))
                .collect::<Result<Vec<_>, String>>()?;
            let ext = attributed_ext(&broker, &tools, &known, None, args.ext.as_deref())?;
            let abort = v.get("abortId").and_then(Value::as_str);
            broker
                .ask_until(
                    &crate::broker::Request::surface(),
                    Some(&ext),
                    None,
                    None,
                    abort,
                )
                .await
                .map_err(|e| e.to_string())?;
            let now_ms = clock.now_ms();
            tokio::task::spawn_blocking(move || {
                surfaces
                    .slots_declare(&ext, slots, &remove, now_ms)
                    .map(|()| "null".to_string())
                    .map_err(surface_error)
            })
            .await
            .map_err(|e| format!("SqlError: ui_slots_declare panicked: {e}"))?
        }
    })
}

/// Arguments of `ui_slot_set`; a wrong-typed `ext` or `call` counts as absent.
#[derive(serde::Deserialize)]
struct UiSlotSetArgs {
    slot: String,
    key: String,
    #[serde(default, rename = "conversationId")]
    conversation_id: Option<String>,
    /// Absent: clear the entry.
    #[serde(default)]
    surface: Option<SlotSurfaceArg>,
    #[serde(default)]
    order: Option<i64>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
}

/// Arguments of `ui_slot_update`; a wrong-typed `ext` or `call` counts as absent.
#[derive(serde::Deserialize)]
struct UiSlotUpdateArgs {
    slot: String,
    key: String,
    #[serde(default, rename = "conversationId")]
    conversation_id: Option<String>,
    path: String,
    /// Required; `null` is a value (it removes an object's key).
    #[serde(default, deserialize_with = "crate::host_args::present")]
    value: Option<Value>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
}

/// Host function `ui_slot_set` `{ext, call?, slot, key, conversationId?, surface?, order?}` ->
/// `null`, called by `pidroid:ui`'s `setSlot`: holds `surface` (`{components, data?,
/// catalogId?}`; the catalog defaults to the app's own) in `slot` under `key` for the
/// extension, in `conversationId`'s scope (else every conversation's), or clears the entry
/// when `surface` is absent ([`SurfaceStore::slot_set`]). The extension is the call's lease
/// holder when `call` names a live call ([`attributed_ext`]), else the module instance's
/// claim. It authorizes `write /ui/surfaces` as `surface_update` does. A bad slot, key or
/// surface is `invalid`; too many keys or too large an entry, `LimitExceeded`.
fn ui_slot_set_fn(
    broker: Arc<Broker>,
    known: KnownExtensions,
    tools: ExtTools,
    surfaces: Arc<SurfaceStore>,
    clock: Arc<dyn Clock>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let (broker, surfaces, clock) = (broker.clone(), surfaces.clone(), clock.clone());
        let (known, tools) = (known.clone(), tools.clone());
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_slot_set arguments: {e}"))?;
            let args: UiSlotSetArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad ui_slot_set arguments: {e}"))?;
            let slot: crate::ui_slots::SlotName =
                args.slot.parse().map_err(|e| format!("invalid: {e}"))?;
            let ext = attributed_ext(
                &broker,
                &tools,
                &known,
                args.call.as_deref(),
                args.ext.as_deref(),
            )?;
            let abort = v.get("abortId").and_then(Value::as_str);
            broker
                .ask_until(
                    &crate::broker::Request::surface(),
                    Some(&ext),
                    args.call.as_deref(),
                    None,
                    abort,
                )
                .await
                .map_err(|e| e.to_string())?;
            let now_ms = clock.now_ms();
            tokio::task::spawn_blocking(move || {
                let entry = args.surface.map(SlotSurfaceArg::into_surface);
                surfaces
                    .slot_set(
                        slot,
                        &ext,
                        &args.key,
                        args.conversation_id.as_deref(),
                        entry,
                        args.order.unwrap_or(0),
                        now_ms,
                    )
                    .map(|()| "null".to_string())
                    .map_err(surface_error)
            })
            .await
            .map_err(|e| format!("SqlError: ui_slot_set panicked: {e}"))?
        }
    })
}

/// Host function `ui_slot_update` `{ext, call?, slot, key, conversationId?, path, value}` ->
/// `null`, called by `pidroid:ui`'s `updateSlot`: sets `value` at JSON Pointer `path` in the
/// data of the extension's entry at `(slot, key, conversationId)`
/// ([`SurfaceStore::slot_update`]). Attributed and authorized as [`ui_slot_set_fn`] is. A
/// missing entry is `NotFound`.
fn ui_slot_update_fn(
    broker: Arc<Broker>,
    known: KnownExtensions,
    tools: ExtTools,
    surfaces: Arc<SurfaceStore>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let (broker, surfaces) = (broker.clone(), surfaces.clone());
        let (known, tools) = (known.clone(), tools.clone());
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_slot_update arguments: {e}"))?;
            let mut args: UiSlotUpdateArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad ui_slot_update arguments: {e}"))?;
            let value = args
                .value
                .take()
                .ok_or("invalid: ui_slot_update needs a value")?;
            let slot: crate::ui_slots::SlotName =
                args.slot.parse().map_err(|e| format!("invalid: {e}"))?;
            let ext = attributed_ext(
                &broker,
                &tools,
                &known,
                args.call.as_deref(),
                args.ext.as_deref(),
            )?;
            let abort = v.get("abortId").and_then(Value::as_str);
            broker
                .ask_until(
                    &crate::broker::Request::surface(),
                    Some(&ext),
                    args.call.as_deref(),
                    None,
                    abort,
                )
                .await
                .map_err(|e| e.to_string())?;
            tokio::task::spawn_blocking(move || {
                surfaces
                    .slot_update(
                        slot,
                        &ext,
                        &args.key,
                        args.conversation_id.as_deref(),
                        &args.path,
                        value,
                    )
                    .map(|()| "null".to_string())
                    .map_err(surface_error)
            })
            .await
            .map_err(|e| format!("SqlError: ui_slot_update panicked: {e}"))?
        }
    })
}

/// A [`SurfaceError`] as JS sees it: `invalid: …`, `LimitExceeded: …`, `NotFound: …` or `SqlError: …`.
pub(crate) fn surface_error(e: SurfaceError) -> String {
    match e {
        SurfaceError::Invalid(why) => format!("invalid: {why}"),
        e @ SurfaceError::TooLarge(_) => e.to_string(),
        SurfaceError::NotFound(what) => format!("NotFound: no surface {what}"),
        e => format!("SqlError: {e}"),
    }
}

/// [`surface_update_fn`]'s update, once `surface:write` is authorized.
fn surface_update(
    surfaces: &SurfaceStore,
    now_ms: u64,
    args: &SurfaceUpdateArgs,
    value: Value,
) -> Result<Value, String> {
    let updated = surfaces
        .update_data(
            &args.surface_id,
            args.conversation_id.as_deref(),
            &args.path,
            value,
            now_ms,
        )
        .map_err(surface_error)?;
    Ok(json!({ "updated": updated }))
}

/// The JSON of a call result the agent expects no bytes in.
fn json_result(m: Message) -> Result<String, RuntimeError> {
    if m.bufs.is_empty() {
        Ok(m.json)
    } else {
        Err(RuntimeError::Js("result carries buffers".into()))
    }
}

/// Delivers answer `a` to its task as the approval signal, and marks it delivered unless the
/// signal was refused as `invalid` or the call failed (then the next boot tries again).
///
/// It also hands the runtime the tasks still waiting on a card ([`Broker::waiting_tasks`],
/// which the answer already updated), ahead of [`push_waiting`]: once an answer's delivery has
/// returned, the runtime no longer counts the answered call as waiting on the user (plan 2c
/// Task 6 M1), so a resume right after it waits for the call's work.
///
/// The runtime first waits a bounded time for the model of the call's conversation, unless
/// `model_awaited`: a start waits once for all its answers ([`finish_parts`]).
async fn deliver_answer(
    rt: &Arc<dyn AgentRuntime>,
    broker: &Broker,
    a: &Answered,
    model_awaited: bool,
) {
    // A surface link's approval (`App::open_link`) has no parked task in the runtime: the app
    // acts on its answer itself.
    if !crate::asks::has_task(&a.task_id) {
        if let Err(e) = broker.mark_delivered(&a.id) {
            log::error!(target: "pidroid::agent", "marking {} delivered: {e}", a.id.0);
        }
        return;
    }
    let decision = if a.allow { "allow" } else { "deny" };
    let waiting = broker.waiting_tasks();
    let args =
        Message::json(json!([a.task_id, a.id.0, decision, waiting, model_awaited]).to_string());
    let res = rt.call(MODULE, "deliverApproval", args).await;
    let result = res
        .and_then(json_result)
        .map_err(|e| e.to_string())
        .and_then(|out| serde_json::from_str::<String>(&out).map_err(|e| e.to_string()));
    match result.as_deref() {
        Ok("delivered" | "duplicate" | "closed" | "not_found") => {
            if let Err(e) = broker.mark_delivered(&a.id) {
                log::error!(target: "pidroid::agent", "marking {} delivered: {e}", a.id.0);
            }
        }
        other => {
            log::warn!(target: "pidroid::agent", "approval {} not delivered: {other:?}", a.id.0)
        }
    }
}

/// Tells the current runtime, on every change, which tool tasks have a host call waiting on a
/// card ([`Broker::waiting_tasks`]): the runtime's `waitingChanged(taskIds)`. Ends with the
/// agent's parts (or when aborted); a failed call is logged, and the next change sends the set
/// again.
async fn push_waiting(
    mut changes: watch::Receiver<Vec<String>>,
    parts: std::sync::Weak<RwLock<Parts>>,
) {
    while changes.changed().await.is_ok() {
        let tasks = changes.borrow_and_update().clone();
        let Some(parts) = parts.upgrade() else {
            return;
        };
        let rt = parts.read().await.rt.clone();
        drop(parts);
        let args = Message::json(json!([tasks]).to_string());
        if let Err(e) = rt.call(MODULE, "waitingChanged", args).await {
            log::warn!(target: "pidroid::agent", "waitingChanged: {e}");
        }
    }
}

/// Stops the runtime and waits until its storage and egress are closed: open transactions
/// rolled back, in-flight requests aborted, connections closed. Fails if they stay in use.
async fn close_parts(p: &mut Parts) -> Result<(), AgentError> {
    // Host calls still waiting on a card end now; their approvals stay pending, so a rerun of
    // the call finds them (the harness, if it closed, stopped their calls first).
    p.broker.release_waiters();
    tokio::time::timeout(SHUTDOWN_TIMEOUT, p.rt.shutdown())
        .await
        .map_err(|_| {
            AgentError::RestartFailed(format!(
                "runtime thread did not exit within {SHUTDOWN_TIMEOUT:?}"
            ))
        })?;
    // The runtime has exited, so its host functions are gone; this copy of them is the only
    // other owner of storage and egress.
    p.host.clear();
    // Files the old runtime left open, and what its writers staged, must not outlive it, even if
    // an in-flight call still holds the VFS.
    p.vfs.close_files();
    if let Some(sqlite) = p.sqlite.take() {
        match Arc::try_unwrap(sqlite) {
            // Dropping it closes every connection (SQLite rolls back an open transaction).
            Ok(sqlite) => drop(sqlite),
            Err(sqlite) => {
                p.sqlite = Some(sqlite);
                return Err(AgentError::RestartFailed("storage is still in use".into()));
            }
        }
    }
    if let Some(egress) = p.egress.take() {
        match Arc::try_unwrap(egress) {
            Ok(egress) => {
                tokio::time::timeout(
                    SHUTDOWN_TIMEOUT,
                    tokio::task::spawn_blocking(move || egress.shutdown()),
                )
                .await
                .map_err(|_| {
                    AgentError::RestartFailed(format!(
                        "egress did not stop within {SHUTDOWN_TIMEOUT:?}"
                    ))
                })?
                .map_err(|e| AgentError::RestartFailed(format!("egress shutdown: {e}")))?;
            }
            Err(egress) => {
                p.egress = Some(egress);
                return Err(AgentError::RestartFailed("egress is still in use".into()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod interface_tests {
    #[test]
    fn interface_refusal_names_both_versions() {
        assert_eq!(
            super::interface_refusal(Some(super::INTERFACE_VERSION + 1)),
            format!(
                "this JavaScript speaks interface {}, but PiDroid {}",
                super::INTERFACE_VERSION + 1,
                super::INTERFACE_VERSION
            )
        );
        assert_eq!(
            super::interface_refusal(None),
            format!(
                "this JavaScript has no interface version, but PiDroid {}",
                super::INTERFACE_VERSION
            )
        );
    }

    /// A throwing or missing `interfaceVersion()` is the interface refusal, not a raw JS error;
    /// the right number passes, a wrong one names both versions.
    #[cfg(feature = "test-hooks")]
    #[tokio::test]
    async fn throwing_or_missing_interface_version_is_refused() {
        use crate::runtime::{AgentRuntime, HostTable, RuntimeHandle, RuntimeLimits, Trust};
        let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()).unwrap();
        let ok = format!(
            "export function interfaceVersion() {{ return {}; }}",
            super::INTERFACE_VERSION
        );
        let wrong = format!(
            "export function interfaceVersion() {{ return {}; }}",
            super::INTERFACE_VERSION + 1
        );
        let cases = [
            ("ok", ok.as_str(), None),
            (
                "wrong",
                wrong.as_str(),
                Some(super::interface_refusal(Some(super::INTERFACE_VERSION + 1))),
            ),
            (
                "throws",
                "export function interfaceVersion() { throw new Error('boom'); }",
                Some(super::interface_refusal(None)),
            ),
            (
                "missing",
                "export function other() { return 1; }",
                Some(super::interface_refusal(None)),
            ),
            (
                "text",
                "export function interfaceVersion() { return 'x'; }",
                Some(super::interface_refusal(None)),
            ),
        ];
        for (name, source, want) in cases {
            AgentRuntime::load_module(&rt, name, source.into(), Trust::Bundled)
                .await
                .unwrap();
            let got = super::check_interface_version(&rt, name).await;
            match want {
                None => assert_eq!(got, Ok(()), "{name}"),
                Some(text) => {
                    assert_eq!(got, Err(crate::runtime::RuntimeError::Js(text)), "{name}")
                }
            }
        }
        rt.shutdown().await;
    }
}

#[cfg(all(test, not(feature = "test-hooks")))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn origin_rewrite_refused_without_test_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let cipher = crate::secrets::FileKeyCipher::open_or_create(
            &dir.path().join("keys"),
            &crate::secrets::PlainKey,
        );
        let mut cfg = AgentConfig::new(dir.path().to_path_buf(), Arc::new(cipher.unwrap()));
        cfg.origin_rewrites = vec![(
            "https://api.example.com".into(),
            "http://127.0.0.1:9".into(),
        )];
        let res = Agent::start(cfg).await;
        assert!(
            matches!(res, Err(AgentError::OriginRewriteUnsupported)),
            "{:?}",
            res.err()
        );
    }
}
