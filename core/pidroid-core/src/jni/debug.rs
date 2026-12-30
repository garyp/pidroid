//! Debug build only (`test-hooks`): `app.pidroid.debug.DebugNative.debugCall(op, json)`, the
//! self-tests' way into the core. JSON in, JSON out; a failure is `{"error"}`, never thrown.
//! Later tasks add their ops to [`call`]. `startMockProvider()` starts the debug mock model server
//! (`test_support::mock_provider`, spec C25) the debug APK's turns go to.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ::jni::objects::{JObject, JString};
use ::jni::EnvUnowned;
use pidroid_convert_wire::{BUNDLE_DEADLINE, COMPLETE, UNCAPPED};
use serde::Deserialize;
use serde_json::{json, Value};
use test_support::mock_provider::{McpOAuthArm, MockProvider, OAuthArm, MOCK_PORT};

use super::{builtin_mock_rewrites, entry, error_json, status_json, Core, CORE};
use crate::agent::{store_provider_key, Agent, AgentConfig, SubmitOutcome};
use crate::app::AppError;
use crate::broker::capability::Defaults;
use crate::broker::capability::Mode;
use crate::broker::path::{self, Match, Verb};
use crate::broker::{Broker, Clock, GrantScope, GrantSpec, JobScope, SystemClock};
use crate::conformance;
use crate::convert::{
    bundle_memory_need, BundleError, BundleInput, ConvertError, Converter, ImageLimits, Op,
    BUNDLE_MAX_OUTPUT_BYTES,
};
use crate::convert_probe::{self, write_probe_tar};
use crate::disk_space::DiskSpace;
use crate::html_text::CONVERT_TIMEOUT;
use crate::jsbuild::packages::{add, tarball_url, FetchEnv, Integrity, LockEntry, PackageStore};
use crate::policy::PolicyStore;
use crate::runtime::Message;
use crate::secrets::{FileKeyCipher, PlainKey, SecretCipher, KEY_FILE};

/// The Keystore alias the self-tests wrap with; never the app's `pidroid-secrets-wrap-v1` (Q1).
const PROBE_ALIAS: &str = "pidroid-selftest-wrap";
/// The provider key of every self-test: never a real key.
const TEST_KEY: &str = "test-key";

/// Stores [`TEST_KEY`] as the first built-in row's key in the scratch data directory `dir`, as
/// the desktop tests' `common::keyed_row` does (plan Decision 12; no row is named, C21).
fn store_test_key(dir: &Path, cipher: Arc<dyn SecretCipher>) -> Result<(), String> {
    let row = crate::providers::BUILTINS
        .first()
        .ok_or("no built-in provider ships")?;
    store_provider_key(dir, cipher, row.id, TEST_KEY).map_err(|e| e.to_string())
}

/// `String debugCall(String op, String json)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_debug_DebugNative_debugCall<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    op: JString<'caller>,
    args: JString<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |env| {
        let op = op.try_to_string(env)?;
        let args = args.try_to_string(env)?;
        let out = serde_json::from_str::<Value>(&args)
            .map_err(|e| format!("{op}: bad arguments: {e}"))
            .and_then(|args| call(&op, args));
        Ok(match out {
            Ok(v) => v.to_string(),
            Err(e) => error_json(e),
        })
    })
}

/// The debug mock model server, once [`start_mock`] started it: it serves for the process's life.
static MOCK: Mutex<Option<MockProvider>> = Mutex::new(None);

/// Starts the mock on `127.0.0.1:`[`MOCK_PORT`] on its own thread and runtime (not the core's), or
/// returns the running one's origin: `{"origin"}`, or `{"error"}` with why it did not start (its
/// port is taken); a later call tries again.
fn start_mock() -> String {
    let mut mock = MOCK.lock().unwrap_or_else(|e| e.into_inner());
    if mock.is_none() {
        match MockProvider::start(MOCK_PORT) {
            Ok(m) => *mock = Some(m),
            Err(e) => return error_json(e),
        }
    }
    json!({ "origin": mock.as_ref().map(MockProvider::origin) }).to_string()
}

/// `String startMockProvider()`: [`start_mock`]. Needs no core: the app calls it before `init`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_debug_DebugNative_startMockProvider<'caller>(
    unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
) -> JString<'caller> {
    entry(unowned_env, |_env| Ok(start_mock()))
}

/// The running mock, for the `mock*` ops.
fn with_mock<T>(f: impl FnOnce(&MockProvider) -> T) -> Result<T, String> {
    let mock = MOCK.lock().unwrap_or_else(|e| e.into_inner());
    mock.as_ref()
        .map(f)
        .ok_or_else(|| "the mock is not running".to_string())
}

fn core() -> Result<&'static Core, String> {
    CORE.get()
        .ok_or_else(|| "the core is not initialized".to_string())
}

fn parse<T: for<'de> Deserialize<'de>>(op: &str, args: Value) -> Result<T, String> {
    serde_json::from_value(args).map_err(|e| format!("{op}: bad arguments: {e}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirArgs {
    dir: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StorageArgs {
    dir: PathBuf,
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceArgs {
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BootArgs {
    n: usize,
    /// Boot with the build already in the bytecode cache (true: one boot in a scratch dir
    /// builds it first, and each timed boot starts from a copy of that dir's `js/`) or from a
    /// fresh dir, which builds PiDroid's JavaScript on the phone first (false: the cold start).
    cached: bool,
    /// Unpack `/resources` into each fresh dir before the clock starts.
    #[serde(default)]
    preinstalled: bool,
}

/// `anytypeFake`: `start`, `rotate`, `approve`, `reset` or `status`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FakeArgs {
    op: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectArgs {
    remote: bool,
}

/// `turnTimes`: `turns` turns T (`chunks` chunks, three tool calls, `chunks / 2` more), then
/// `turns` long-reply turns of `longChunks` chunks (none when 0), the chunks `gapMs` apart.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TurnTimesArgs {
    turns: usize,
    chunks: usize,
    long_chunks: usize,
    #[serde(default = "default_gap_ms")]
    gap_ms: u64,
}

fn default_gap_ms() -> u64 {
    5
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct KillArgs {
    /// Kill during a turn (with the runtime busy in JS), or with nothing in flight.
    mid_turn: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StallArgs {
    #[serde(default)]
    ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TurnArgs {
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ClockArgs {
    at_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantArgs {
    verb: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VfsArgs {
    #[serde(rename = "fn")]
    name: String,
    args: Value,
    /// UTF-8 text attached as buffer 0 (`{"$buf": 0}` in `args`), for `vfs_write`.
    data: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct HtmlTextArgs {
    html: String,
    max_out: usize,
}

/// `htmlText {html, maxOut}`: the core's own HTML converter path (the Android bridge's
/// `Converter`: JNI upcall, `ConvertClient`, the isolated service) with
/// [`CONVERT_TIMEOUT`]: `{text, cut, ms}` or `{failure: "timeout|crashed|failed", message, ms}`.
fn html_text(core: &Core, a: HtmlTextArgs) -> Result<Value, String> {
    let started = std::time::Instant::now();
    let res = crate::html_text::convert(
        core.bridge.as_ref(),
        a.html.as_bytes(),
        a.max_out,
        CONVERT_TIMEOUT,
    );
    let ms = started.elapsed().as_millis() as u64;
    Ok(match res {
        Ok(t) => json!({ "text": t.text, "cut": t.cut, "ms": ms }),
        Err(e) => {
            let failure = match &e {
                ConvertError::Timeout => "timeout",
                ConvertError::Crashed(_) | ConvertError::Panicked(_) => "crashed",
                ConvertError::Failed(_) => "failed",
                ConvertError::Busy => "busy",
            };
            json!({ "failure": failure, "message": e.to_string(), "ms": ms })
        }
    })
}

/// `extTests {}`: the shipped `ask-before-sharing` example's own suite (`/resources/examples/
/// extensions/ask-before-sharing`, as unpacked at start) through the agent's `ExtTests`, the
/// zero-capability sandbox included: `{passed, failed, ms, pid}` (counts, the run's time and the
/// last job's child pid as `ProcessSandbox` recorded it, or null), or `{refused}` when the run
/// itself failed. The pid is the child's own report (`IRuntime.probe`): test evidence only.
fn ext_tests(core: &Core) -> Result<Value, String> {
    let dir = core
        .app
        .cfg
        .agent
        .data_dir
        .join("vfs/resources/examples/extensions/ask-before-sharing");
    let snap = crate::ext::read_draft(&dir)?;
    let res = core
        .rt
        .block_on(
            core.app
                .with_agent(async |agent: &Agent| agent.extension_tests().run(&snap).await),
        )
        .map_err(|e| e.to_string())?;
    Ok(match res {
        Ok(r) => json!({
            "passed": r.passed_count,
            "failed": r.failed_count,
            "ms": r.ms,
            "pid": core.sandbox.last_pid(),
        }),
        Err(e) => json!({ "refused": e.to_string() }),
    })
}

/// `codemodeProbe {spawns?, roundtrips?, referenceBytes?, referenceParts?, stopAfterMs?}`:
/// codemode's measurements (plan 2c Task 11, [`crate::codemode::probe`]) on the app's own
/// spawner, the isolated `CodemodeService`: `{spawnMs, spawnMedianMs, roundtripMs, referenceMs,
/// stopMs, computeMs, ...}`. Blocks for the whole probe (about half a minute on the emulator).
fn codemode_probe(core: &Core, a: crate::codemode::probe::ProbeArgs) -> Result<Value, String> {
    let spawner: Arc<dyn crate::codemode::CodemodeSpawner> =
        Arc::new(core.bridge.codemode_spawner());
    let probe = crate::codemode::probe::run(spawner, &a)?;
    serde_json::to_value(probe).map_err(|e| e.to_string())
}

/// `debugCountValue {}`: how often the test-only `debug_count` tool ran in the app's agent, the
/// line count of its `/workspace/debug-count.txt` (0 when it never ran): `{count}`.
fn debug_count_value(core: &Core) -> Result<Value, String> {
    let path = core
        .app
        .cfg
        .agent
        .data_dir
        .join("vfs/workspace/debug-count.txt");
    let count = match std::fs::read_to_string(&path) {
        Ok(text) => text.lines().count(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    Ok(json!({ "count": count }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TranspileArgs {
    path: String,
    source: String,
}

/// `transpile {path, source}`: the core's extension transpile path
/// ([`crate::ext::transpile`]: the Android bridge's `Converter`, JNI upcall, `ConvertClient`,
/// the isolated service): `{js, ms}` or `{refused, ms}` (an `error` would fail the debug call).
fn transpile(core: &Core, a: TranspileArgs) -> Result<Value, String> {
    let started = std::time::Instant::now();
    let res = crate::ext::transpile(core.bridge.as_ref(), &a.path, &a.source);
    let ms = started.elapsed().as_millis() as u64;
    Ok(match res {
        Ok(js) => json!({ "js": js, "ms": ms }),
        Err(e) => json!({ "refused": e.to_string(), "ms": ms }),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ImagePrepareArgs {
    /// A file in the app's own storage (a self-test fixture).
    path: PathBuf,
    max_width: Option<u32>,
    max_height: Option<u32>,
    max_bytes: Option<usize>,
}

/// `imagePrepare {path, maxWidth?, maxHeight?, maxBytes?}`: `image_prepare`'s own path (the
/// Android bridge's `Converter`: JNI upcall, `ConvertClient`, the isolated service) on the file
/// at `path`, default limits 2000×2000 and 4.5 MiB: the reply with `data` replaced by its
/// length (`dataLen`) and `error` renamed `refused` (an `error` would fail the debug call), plus
/// `ms`.
fn image_prepare(core: &Core, a: ImagePrepareArgs) -> Result<Value, String> {
    let bytes = std::fs::read(&a.path).map_err(|e| format!("{}: {e}", a.path.display()))?;
    let limits = ImageLimits {
        max_width: a.max_width.unwrap_or(2000),
        max_height: a.max_height.unwrap_or(2000),
        max_bytes: a.max_bytes.unwrap_or(4_718_592),
    };
    let started = std::time::Instant::now();
    let mut reply = crate::images::prepare(core.bridge.as_ref(), &bytes, limits);
    let ms = started.elapsed().as_millis() as u64;
    if let Some(data) = reply.get("data").and_then(Value::as_str).map(str::len) {
        reply["dataLen"] = json!(data);
        reply.as_object_mut().map(|o| o.remove("data"));
    }
    if let Some(e) = reply.as_object_mut().and_then(|o| o.remove("error")) {
        reply["refused"] = e;
    }
    reply["ms"] = json!(ms);
    Ok(reply)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthArmArgs {
    arm: String,
    expires_in: Option<i64>,
}

fn oauth_arm(a: OAuthArmArgs) -> Result<OAuthArm, String> {
    Ok(match a.arm.as_str() {
        "invalid_grant" => OAuthArm::InvalidGrant,
        "not_eligible" => OAuthArm::NotEligible,
        "missing_scope" => OAuthArm::MissingScope,
        "missing_id_token" => OAuthArm::MissingIdToken,
        "no_refresh_token" => OAuthArm::NoRefreshToken,
        "server_error" => OAuthArm::ServerError,
        "expires_in" => OAuthArm::ExpiresIn(
            a.expires_in
                .ok_or("mockArmOAuth: expires_in needs expiresIn")?,
        ),
        other => return Err(format!("mockArmOAuth: unknown arm {other:?}")),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct McpOAuthArmArgs {
    arm: String,
    expires_in: Option<i64>,
    /// The pause of `stall` and `stall_metadata`, in milliseconds.
    ms: Option<u64>,
}

fn mcp_oauth_arm(a: McpOAuthArmArgs) -> Result<McpOAuthArm, String> {
    let pause = |arm: &str| {
        a.ms.map(std::time::Duration::from_millis)
            .ok_or(format!("mockArmMcpOAuth: {arm} needs ms"))
    };
    Ok(match a.arm.as_str() {
        "invalid_grant" => McpOAuthArm::InvalidGrant,
        "invalid_client" => McpOAuthArm::InvalidClient,
        "server_error" => McpOAuthArm::ServerError,
        "stall" => McpOAuthArm::Stall(pause("stall")?),
        "wrong_token_type" => McpOAuthArm::WrongTokenType,
        "expires_in" => McpOAuthArm::ExpiresIn(
            a.expires_in
                .ok_or("mockArmMcpOAuth: expires_in needs expiresIn")?,
        ),
        "no_expires_in" => McpOAuthArm::NoExpiresIn,
        "no_refresh_token" => McpOAuthArm::NoRefreshToken,
        "insufficient_scope" => McpOAuthArm::InsufficientScope,
        "revoke" => McpOAuthArm::Revoke,
        "stall_metadata" => McpOAuthArm::StallMetadata(pause("stall_metadata")?),
        other => return Err(format!("mockArmMcpOAuth: unknown arm {other:?}")),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceCheckArgs {
    source: String,
    op: String,
    reply: String,
}

/// `deviceCheck {source, op, reply}`: Kotlin's raw `reply` to `op` of the release source
/// `source` through [`crate::device::result::check_reply`] with no call's list check (B30, the
/// handler consistency self-test): `{ok: <checked value>}` or `{error: <DeviceError>}`. Its
/// result goes only to the self-test, never to a model.
fn device_check(a: DeviceCheckArgs) -> Result<Value, String> {
    let src = crate::device::decl::sources()
        .release()
        .find(|s| s.path == a.source)
        .ok_or_else(|| format!("deviceCheck: no release source {:?}", a.source))?;
    let op = src
        .ops
        .get(&a.op)
        .ok_or_else(|| format!("deviceCheck: {} has no op {:?}", a.source, a.op))?;
    Ok(
        match crate::device::result::check_reply(op, src, &a.reply, None) {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "error": e }),
        },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageArgs {
    name: String,
    version: String,
    integrity: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageAddArgs {
    packages: Vec<PackageArgs>,
}

/// The store the package ops use, in the cache directory.
fn selftest_store() -> PathBuf {
    std::env::temp_dir().join("selftest-store")
}

/// `packageAdd {packages: [{name, version, integrity}]}`: empties the self-tests' store and
/// [`packages::add`]s these from the real npm registry, under the running agent's egress and
/// with the isolated converter: `{ms, packages: [{name, version, bytes, tarballBytes, meta,
/// manifest}]}` (`meta` and `manifest` are the stored `meta.json` and `package.json`), or
/// `{error}`.
fn package_add(core: &Core, a: PackageAddArgs) -> Result<Value, String> {
    let entries = a
        .packages
        .into_iter()
        .map(|p| {
            LockEntry {
                resolved: tarball_url(&p.name, &p.version),
                name: p.name,
                version: p.version,
                integrity: p.integrity,
            }
            .check()
            .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, String>>()?;
    let dir = selftest_store();
    let _ = std::fs::remove_dir_all(&dir);
    let store = Arc::new(
        PackageStore::open(dir.clone(), None, DiskSpace::default()).map_err(|e| e.to_string())?,
    );
    let converter: Arc<dyn Converter> = core.bridge.clone();
    let ms = core.rt.block_on(async {
        let (fetch, broker) = core
            .app
            .with_agent(async |agent: &Agent| (agent.private_fetch().await, agent.broker().clone()))
            .await
            .map_err(|e| e.to_string())?;
        let env = FetchEnv {
            broker,
            fetch: fetch.map_err(|e| e.to_string())?,
            converter,
        };
        let started = std::time::Instant::now();
        add(&store, &env, &entries, &|_| {})
            .await
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(started.elapsed().as_millis() as u64)
    })?;
    let stored = entries
        .iter()
        .map(|entry| {
            let found = store.get(&entry.integrity).ok_or("not stored")?;
            let folder = dir.join("downloaded").join(entry.integrity.hex());
            let json = |path: PathBuf| -> Result<Value, String> {
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())
            };
            Ok(json!({
                "name": found.name,
                "version": found.version,
                "bytes": found.bytes,
                "tarballBytes": std::fs::metadata(folder.join("pkg.tgz")).map_err(|e| e.to_string())?.len(),
                "meta": json(folder.join("meta.json"))?,
                "manifest": json(found.files.join("package.json"))?,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!({ "ms": ms, "packages": stored }))
}

/// `packageBundleBase {}`: the base tree bundled as PiDroid's own code is
/// ([`Converter::bundle`], its input bounded, so not limited): `{ok, free, ms, why?}`.
fn package_bundle_base(core: &Core) -> Result<Value, String> {
    let tar = base_tree(core)?.to_tar();
    let free = core.bridge.free_memory().ok().flatten();
    let started = std::time::Instant::now();
    let built = core.bridge.bundle(&tar, BUNDLE_DEADLINE);
    // `why`, not `error`: a build that fails is this op's answer.
    Ok(json!({
        "ok": built.is_ok(),
        "free": free,
        "inputBytes": tar.len(),
        "ms": started.elapsed().as_millis() as u64,
        "why": built.err().map(|e| e.to_string()),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SetBundleArgs {
    /// The size of the generated modules, and into how many files.
    megabytes: usize,
    files: usize,
    /// A package of the self-tests' store (`packageAdd`), bundled in as `stored-<name>`.
    stored: Option<PackageArgs>,
    /// Whether the size is stated, so that a set that cannot fit is refused at once. Without it
    /// the converter's limit is what stops it.
    estimate: bool,
}

/// `packageBundle {..}`: the base tree with a set added, bundled between files
/// ([`Converter::bundle_to_file`]): `{ok, free, inputBytes, setBytes, outBytes, ms, why?}`.
fn package_bundle(core: &Core, a: SetBundleArgs) -> Result<Value, String> {
    let dir = probe_dir()?;
    let tar = dir.join("set.tar");
    let mut base = base_tree(core)?;
    let base_bytes = base.to_tar().len() as u64;
    if let Some(p) = &a.stored {
        add_stored(&mut base, p)?;
    }
    let input_bytes =
        write_probe_tar(&base, a.megabytes, a.files, &tar).map_err(|e| e.to_string())?;
    drop(base);
    let set_bytes = input_bytes.saturating_sub(base_bytes);
    let out = dir.join("set.out");
    let input = std::fs::File::open(&tar).map_err(|e| e.to_string())?;
    let free = core.bridge.free_memory().ok().flatten();
    let started = std::time::Instant::now();
    let built = if a.estimate {
        let size = BundleInput {
            bytes: input_bytes,
            set_bytes,
        };
        core.bridge.bundle_to_file(
            Box::new(input),
            size,
            &out,
            &DiskSpace::default(),
            BUNDLE_DEADLINE,
            None,
        )
    } else {
        over_limit(core, input, input_bytes, set_bytes, free.unwrap_or(0))
    };
    let ms = started.elapsed().as_millis() as u64;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(json!({
        "ok": built.is_ok(),
        "free": free,
        "inputBytes": input_bytes,
        "setBytes": set_bytes,
        "outBytes": built.as_ref().ok(),
        "ms": ms,
        "why": built.as_ref().err().map(ToString::to_string),
    }))
}

/// A build under the limit of `free` bytes, started whatever it is expected to need: the
/// converter's limit is what stops it. Gives the output's length.
fn over_limit(
    core: &Core,
    input: std::fs::File,
    input_bytes: u64,
    set_bytes: u64,
    free: u64,
) -> Result<u64, BundleError> {
    let op = Op::Bundle {
        max_out: UNCAPPED,
        memory: free,
    };
    let mut out = core
        .bridge
        .open(op, Box::new(input), BUNDLE_DEADLINE)
        .map_err(|e| BundleError::Unavailable(e.to_string()))?;
    let (mut length, mut last) = (0, None);
    let mut piece = vec![0; 64 << 10];
    loop {
        match out.read(&mut piece) {
            Ok(0) => break,
            Ok(n) => {
                length += n as u64;
                last = Some(piece[n - 1]);
            }
            Err(e) => return Err(BundleError::Unavailable(e.to_string())),
        }
    }
    if last == Some(COMPLETE) {
        Ok(length)
    } else {
        Err(BundleError::Memory {
            needed: bundle_memory_need(input_bytes, set_bytes),
            free,
            started: true,
        })
    }
}

/// Adds the stored package `p` to `tree` under `node_modules/stored-<name>/`, and a use of it
/// to the entry.
fn add_stored(tree: &mut pidroid_bundle::Tree, p: &PackageArgs) -> Result<(), String> {
    let integrity = Integrity::parse(&p.integrity).ok_or("a bad integrity")?;
    let store = selftest_store().join("downloaded").join(integrity.hex());
    let files = store.join("files");
    let folder = format!("node_modules/stored-{}", p.name);
    let mut left = vec![files.clone()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                left.push(path);
                continue;
            }
            let relative = path.strip_prefix(&files).map_err(|e| e.to_string())?;
            tree.files.insert(
                format!("{folder}/{}", relative.display()),
                std::fs::read(&path).map_err(|e| e.to_string())?,
            );
        }
    }
    let entry = tree.files.get_mut("src/entry.ts").ok_or("no entry")?;
    entry.extend_from_slice(
        format!(
            "\nimport * as __stored from \"stored-{}\";\n(globalThis as any).__pidroidStored = __stored;\n",
            p.name
        )
        .as_bytes(),
    );
    Ok(())
}

/// `convertStreamBundle {}`: a small tree bundled through the isolated service both ways, held
/// whole and streamed: `{same, bytes}`.
fn convert_stream_bundle(core: &Core) -> Result<Value, String> {
    let config = json!({
        "shims": {}, "inject": [],
        "pidroidModules": {"surface": ["ext"], "device": ["ext"], "html": ["ext"]},
        "publicBuiltins": [], "virtualSpecs": [], "stampedPackages": [],
        "banned": [], "required": [], "noSideEffects": [], "browserBuilds": [],
        "preludeMarker": "(function (bridge,"
    });
    let mut tree = pidroid_bundle::Tree::default();
    tree.files
        .insert("build-config.json".into(), config.to_string().into_bytes());
    tree.files.insert(
        "src/entry.ts".into(),
        b"export const x: number = 1;\n".to_vec(),
    );
    let tar = tree.to_tar();
    let op = Op::Bundle {
        max_out: BUNDLE_MAX_OUTPUT_BYTES,
        memory: 0,
    };
    let whole = core
        .bridge
        .run(op, &tar, BUNDLE_MAX_OUTPUT_BYTES + 2, BUNDLE_DEADLINE)
        .map_err(|e| e.to_string())?;
    let mut streamed = Vec::new();
    core.bridge
        .open(op, Box::new(std::io::Cursor::new(tar)), BUNDLE_DEADLINE)
        .map_err(|e| e.to_string())?
        .read_to_end(&mut streamed)
        .map_err(|e| e.to_string())?;
    Ok(json!({ "same": whole == streamed, "bytes": streamed.len() }))
}

/// The base tree, as the agent's start installed it.
fn base_tree(core: &Core) -> Result<pidroid_bundle::Tree, String> {
    crate::jsbuild::install_base_unseeded(&core.app.cfg.agent.data_dir)
        .and_then(|base| base.load_tree_verified())
        .map_err(|e| format!("the base tree: {e}"))
}

/// A folder of the probes', in the cache directory, emptied first.
fn probe_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("selftest-probe");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// `convertStreamKill {}`: starts a streamed bundle that takes seconds and closes it while it
/// runs: `{closedAfterMs}`. The self-test then checks that the process died.
fn convert_stream_kill(core: &Core) -> Result<Value, String> {
    let dir = probe_dir()?;
    let tar = dir.join("kill.tar");
    write_probe_tar(&base_tree(core)?, 16, 160, &tar).map_err(|e| e.to_string())?;
    let input = std::fs::File::open(&tar).map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    let op = Op::Bundle {
        max_out: UNCAPPED,
        memory: 0,
    };
    let stream = core
        .bridge
        .open(op, Box::new(input), BUNDLE_DEADLINE)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(1500));
    drop(stream);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(json!({ "closedAfterMs": started.elapsed().as_millis() as u64 }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct BundleProbeArgs {
    /// The size of the generated modules, and into how many files.
    megabytes: usize,
    files: usize,
    mode: convert_probe::Mode,
}

/// `packageBundleProbe {megabytes, files, mode}`: [`convert_probe::bundle_probe`] of the base
/// tree and the generated modules through the isolated converter.
fn package_bundle_probe(core: &Core, a: BundleProbeArgs) -> Result<Value, String> {
    let dir = probe_dir()?;
    let tar = dir.join("probe.tar");
    // The base tree is let go before the measurement starts.
    write_probe_tar(&base_tree(core)?, a.megabytes, a.files, &tar).map_err(|e| e.to_string())?;
    let report = convert_probe::bundle_probe(core.bridge.as_ref(), &tar, &dir, a.mode);
    let _ = std::fs::remove_dir_all(&dir);
    serde_json::to_value(report).map_err(|e| e.to_string())
}

fn call(op: &str, args: Value) -> Result<Value, String> {
    match op {
        // The mock's model requests so far, and its one-shot stall (`pidroid-stall-once`).
        "mockServed" => with_mock(|m| json!({ "served": m.served() })),
        // `ms` (optional) sets the stall's length; the default is `STALL_MS` (10 s). Phase 4 Task 1's
        // `runtime_child_importance` holds one turn for 12 minutes with it.
        "mockArmStall" => {
            let a: StallArgs = parse(op, args)?;
            with_mock(|m| {
                match a.ms {
                    Some(ms) => m.arm_stall_for(std::time::Duration::from_millis(ms)),
                    None => m.arm_stall(),
                }
                json!({})
            })
        }
        // A handler's raw reply checked as Rust checks a call's (`check_reply`, no list check):
        // `{ok}` or `{error: <DeviceError>}` (Phase 6b Task 8, `handler_output_validates`).
        "deviceCheck" => device_check(parse(op, args)?),
        // Ends a stall in progress now (Phase 4 Task 1: the probe's 12-minute turn, in `finally`).
        "mockReleaseStall" => with_mock(|m| {
            m.release_stall();
            json!({})
        }),
        // The mock OAuth server's next token-route behavior (plan 2h): `arm` is one of
        // `invalid_grant`, `not_eligible`, `missing_scope`, `missing_id_token`, `no_refresh_token`,
        // `server_error`, `expires_in` (with `expiresIn` seconds).
        "mockArmOAuth" => {
            let arm = oauth_arm(parse(op, args)?)?;
            with_mock(|m| {
                m.arm_oauth(arm);
                json!({})
            })
        }
        // The mock MCP authorization server's next behavior (Phase 5): `arm` is one of
        // `invalid_grant`, `invalid_client`, `server_error`, `stall` (with `ms`), `wrong_token_type`,
        // `expires_in` (with `expiresIn` seconds), `no_expires_in`, `no_refresh_token`,
        // `insufficient_scope`, `revoke`, `stall_metadata` (with `ms`).
        "mockArmMcpOAuth" => {
            let arm = mcp_oauth_arm(parse(op, args)?)?;
            with_mock(|m| {
                m.arm_mcp_oauth(arm);
                json!({})
            })
        }
        // What the mock MCP authorization server saw: `{registrations, exchanges, refreshes}`.
        "mockMcpOAuthCounts" => with_mock(|m| {
            let c = m.mcp_oauth_counts();
            json!({
                "registrations": c.registrations,
                "exchanges": c.exchanges,
                "refreshes": c.refreshes,
            })
        }),
        "packageAdd" => package_add(core()?, parse(op, args)?),
        "packageBundleBase" => package_bundle_base(core()?),
        "packageBundle" => package_bundle(core()?, parse(op, args)?),
        "packageBundleProbe" => package_bundle_probe(core()?, parse(op, args)?),
        "convertStreamBundle" => convert_stream_bundle(core()?),
        "convertStreamKill" => convert_stream_kill(core()?),
        "keystoreProbe" => keystore_probe(&parse::<DirArgs>(op, args)?.dir),
        "resourcesUnpack" => resources_unpack(&parse::<DirArgs>(op, args)?.dir),
        "sqliteOptions" => Ok(json!({ "options": conformance::sqlite_compile_options() })),
        "storageConformance" => {
            let a: StorageArgs = parse(op, args)?;
            let v = core()?
                .rt
                .block_on(conformance::run_storage_conformance(&a.dir, a.source))?;
            conformance::check_storage_result(&v).map(|summary| json!({ "summary": summary }))
        }
        "envConformance" => env_conformance(core()?, &parse::<SourceArgs>(op, args)?.source),
        "bootTimes" => boot_times(core()?, parse(op, args)?),
        "turn" => turn(core()?, &parse::<TurnArgs>(op, args)?.text),
        "ensureConversation" => ensure_conversation(core()?),
        // The upgrade test (G17; scripts/emulator-release.sh): the seed runs in the last
        // release's code and the read-back in the new code, so the read-back may require only
        // data that the last release's seed wrote.
        "mockSeedConversation" => seed_conversation(core()?, parse(op, args)?),
        "mockSeedReadBack" => seed_read_back(core()?, parse(op, args)?),
        "transcript" => transcript(core()?),
        "renderUiProbe" => render_ui_probe(core()?),
        "renderHistoryProbe" => render_history_probe(core()?),
        "clockOffset" => {
            // What the budget's local day uses (Q9): bionic's `localtime_r`, asked on every call.
            let at_ms = parse::<ClockArgs>(op, args)?.at_ms;
            Ok(json!({ "offsetSecs": SystemClock.local_offset_secs(at_ms) }))
        }
        "status" => {
            let core = core()?;
            serde_json::from_str(&status_json(&core.app, &core.app.status()))
                .map_err(|e| e.to_string())
        }
        "grantAlways" => grant_always(core()?, parse(op, args)?),
        "configureModelUnchecked" => configure_model_unchecked(core()?, parse(op, args)?),
        "seedSkill" => seed_skill(core()?, parse(op, args)?),
        "awakePause" => {
            let core = core()?;
            core.rt.block_on(core.app.debug_awake_pause());
            Ok(json!({}))
        }
        "vfs" => vfs(core()?, parse(op, args)?),
        "pending" => pending(core()?),
        "htmlText" => html_text(core()?, parse(op, args)?),
        "imagePrepare" => image_prepare(core()?, parse(op, args)?),
        "transpile" => transpile(core()?, parse(op, args)?),
        "extTests" => ext_tests(core()?),
        "codemodeProbe" => codemode_probe(core()?, parse(op, args)?),
        // Phase 4 Task 11: the agent runtime in process or in the isolated `RuntimeService`.
        "selectRuntime" => {
            let remote = parse::<SelectArgs>(op, args)?.remote;
            core()?.runtimes.select(remote);
            Ok(json!({ "remote": remote }))
        }
        "turnTimes" => turn_times(core()?, parse(op, args)?),
        // Task 9 (J47): the in-APK fake Anytype bridge's server and approved flag
        // (`anytype::fake`); needs no core: `FakeBridgeService` may ask before the init.
        "anytypeFake" => crate::anytype::fake::op(&parse::<FakeArgs>(op, args)?.op),
        "killRuntimeChild" => kill_runtime_child(core()?, parse(op, args)?),
        "debugCountValue" => debug_count_value(core()?),
        "suspended" => Ok(json!({ "suspended": core()?.app.debug_suspended() })),
        // The debug APK's heartbeat and tick (`AppConfig`, set in the jni init), so the
        // lifecycle self-tests check the alarm against the value in force, not a copy.
        "heartbeat" => {
            let cfg = &core()?.app.cfg;
            Ok(json!({ "heartbeatMs": cfg.heartbeat_ms, "tickMs": cfg.tick.as_millis() as u64 }))
        }
        // Where `inspect_archive` stages: the app sets TMPDIR to its cache dir.
        "tmpdir" => Ok(json!({ "tmpdir": std::env::temp_dir() })),
        // Journey `looping_edit_watchdog`: see [`source_loop_install`].
        "sourceLoopInstall" => source_loop_install(core()?),
        // Journey `set_aside_retry`: see [`source_set_aside`].
        "sourceSetAside" => source_set_aside(core()?, &args),
        "sourceRestartAgent" => source_restart_agent(core()?),
        _ => Err(format!("unknown op {op:?}")),
    }
}

/// A first-start unpack of the bundled resources (plan 1d Task 4, E2): empties `dir`, then
/// runs [`install_resources`](crate::resources::install_resources) with `dir` as the VFS root
/// and times it. Returns `{"ms", "unpacked", "readme"}` (whether `resources/README.md` exists).
fn resources_unpack(dir: &Path) -> Result<Value, String> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let t0 = std::time::Instant::now();
    let unpacked = crate::resources::install_resources(dir).map_err(|e| e.to_string())?;
    let ms = t0.elapsed().as_millis() as u64;
    let readme = dir.join("resources/README.md").is_file();
    Ok(json!({ "ms": ms, "unpacked": unpacked, "readme": readme }))
}

/// Opens (or creates) a key file in `dir` wrapped by the probe alias, seals a value, opens
/// the key file again with a new cipher and opens the value with it. Returns the key file's
/// wrapper kind byte.
fn keystore_probe(dir: &Path) -> Result<Value, String> {
    let bridge = core()?.bridge.with_alias(PROBE_ALIAS);
    let plain = b"pidroid self-test value";
    let aad = b"selftest";
    let sealed = FileKeyCipher::open_or_create(dir, &bridge)
        .and_then(|c| c.seal(plain, aad))
        .map_err(|e| e.to_string())?;
    let opened = FileKeyCipher::open_or_create(dir, &bridge)
        .and_then(|c| c.open(&sealed, aad))
        .map_err(|e| e.to_string())?;
    if opened.as_slice() != plain {
        return Err("the reopened cipher opened a different value".into());
    }
    let path = dir.join(KEY_FILE);
    let head = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let kind = head
        .get(1)
        .ok_or_else(|| format!("{}: too short", path.display()))?;
    Ok(json!({ "kind": kind, "reopened": true }))
}

/// Durable's env suite in a fresh test-hooks agent in `$TMPDIR/selftest/env` (the app sets
/// TMPDIR to its cache directory), checked with [`conformance::check_env_result`]. That agent
/// has a plain (kind 0) key: it is scratch, and it never touches the app's data directory.
fn env_conformance(core: &Core, source: &str) -> Result<Value, String> {
    let dir = std::env::temp_dir().join("selftest/env");
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let cipher: Arc<dyn SecretCipher> = Arc::new(
        FileKeyCipher::open_or_create(&dir.join("keys"), &PlainKey).map_err(|e| e.to_string())?,
    );
    let mut cfg = AgentConfig::new(dir.clone(), cipher.clone());
    // The app's own runtime factory (the isolated `RuntimeService` unless `selectRuntime`
    // chose otherwise): the desktop default cannot spawn on Android.
    cfg.runtime_factory = core.runtimes.clone();
    // PiDroid's JavaScript builds in the isolated `ConvertService`, as the app's own start does.
    cfg.converter = core.bridge.clone();
    if let Some(to) = &core.mock_origin {
        cfg.origin_rewrites = builtin_mock_rewrites(to);
    }
    store_test_key(&dir, cipher)?;
    core.rt.block_on(async {
        let agent = Agent::start(cfg).await.map_err(|e| e.to_string())?;
        let result = conformance::run_env_conformance(&agent, source).await;
        if let Err(e) = agent.close().await {
            log::warn!("selftest env agent close: {e}");
        }
        let v = result?;
        let counts = json!({
            "generated": v["generated"].as_array().map_or(0, Vec::len),
            "passed": v["passed"].as_array().map_or(0, Vec::len),
            "expectedFailures": v["expectedFailures"],
            "skipped": v["skipped"],
            "failed": v["failed"],
        });
        match conformance::check_env_result(&v) {
            Ok(summary) => Ok(json!({ "summary": summary, "result": counts })),
            Err(e) => Ok(json!({ "error": e, "result": counts })),
        }
    })
}

/// Copies the directory `from` to `to`, recursively.
fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// A measurement: `n` boots of a fresh agent, cold or with the build cached, `{"ms": [..], "median",
/// "phases": [[<phase>, median ms]]}` (the phases of `Agent::start`, in order: `data_dir`,
/// `resources`, `js_load`, `stores`, `runtime_spawn`, `load`, `js_boot`, `after_boot`). Each boot gets a
/// fresh `$TMPDIR/boot-<i>` (the cache dir) holding `test-key` under a plain (kind 0) key, with
/// `/resources` already unpacked when `preinstalled`, times `Agent::start` with the mock
/// origin only, then closes the agent before the next boot (no drop race) and removes the dir.
fn boot_times(core: &Core, a: BootArgs) -> Result<Value, String> {
    if a.n == 0 {
        return Err("bootTimes: n must be at least 1".into());
    }
    let mut ms = Vec::with_capacity(a.n);
    let mut phases: Vec<(&'static str, Vec<f64>)> = Vec::new();
    // The cached boot: one agent starts (and builds) in a scratch dir first; each timed boot then
    // starts from a copy of its `js/` (the base and the bytecode cache).
    let prime = std::env::temp_dir().join("boot-prime");
    if a.cached {
        let cfg_for = |dir: &std::path::Path| -> Result<AgentConfig, String> {
            let cipher: Arc<dyn SecretCipher> = Arc::new(
                FileKeyCipher::open_or_create(&dir.join("keys"), &PlainKey)
                    .map_err(|e| e.to_string())?,
            );
            let mut cfg = AgentConfig::new(dir.to_path_buf(), cipher.clone());
            cfg.runtime_factory = core.runtimes.clone();
            cfg.converter = core.bridge.clone();
            if let Some(to) = &core.mock_origin {
                cfg.origin_rewrites = builtin_mock_rewrites(to);
            }
            store_test_key(dir, cipher)?;
            Ok(cfg)
        };
        let _ = std::fs::remove_dir_all(&prime);
        let cfg = cfg_for(&prime)?;
        core.rt.block_on(async {
            let agent = Agent::start(cfg).await.map_err(|e| e.to_string())?;
            agent.close().await.map_err(|e| format!("close: {e}"))
        })?;
    }
    for i in 0..a.n {
        let dir = std::env::temp_dir().join(format!("boot-{i}"));
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }
        if a.cached {
            copy_tree(&prime.join("js"), &dir.join("js"))
                .map_err(|e| format!("copying the primed js dir: {e}"))?;
        }
        let cipher: Arc<dyn SecretCipher> = Arc::new(
            FileKeyCipher::open_or_create(&dir.join("keys"), &PlainKey)
                .map_err(|e| e.to_string())?,
        );
        let mut cfg = AgentConfig::new(dir.clone(), cipher.clone());
        // In process or in a child, as `selectRuntime` chose (M3).
        cfg.runtime_factory = core.runtimes.clone();
        // PiDroid's JavaScript builds in the isolated `ConvertService`, as the app's own start does.
        cfg.converter = core.bridge.clone();
        if let Some(to) = &core.mock_origin {
            cfg.origin_rewrites = builtin_mock_rewrites(to);
        }
        store_test_key(&dir, cipher)?;
        if a.preinstalled {
            crate::resources::install_resources(&dir.join("vfs")).map_err(|e| e.to_string())?;
        }
        let elapsed = core.rt.block_on(async {
            let t0 = std::time::Instant::now();
            let agent = Agent::start(cfg).await.map_err(|e| e.to_string())?;
            let elapsed = t0.elapsed();
            agent.close().await.map_err(|e| format!("close: {e}"))?;
            Ok::<_, String>(elapsed)
        })?;
        ms.push(elapsed.as_secs_f64() * 1000.0);
        for (name, t) in crate::agent::debug_boot_phases() {
            match phases.iter_mut().find(|(n, _)| *n == name) {
                Some((_, ts)) => ts.push(t),
                None => phases.push((name, vec![t])),
            }
        }
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            log::warn!("bootTimes: {}: {e}", dir.display());
        }
    }
    let phases: Vec<Value> = phases
        .iter()
        .map(|(n, ts)| json!([n, median(ts)]))
        .collect();
    Ok(json!({ "ms": ms, "median": median(&ms), "phases": phases }))
}

/// `turnTimes` (Phase 4 Task 11, the split's measurement): a fresh scratch agent in
/// `$TMPDIR/perf-turns` on the runtime `selectRuntime` chose, against the in-app mock, runs
/// [`TurnTimesArgs`]' turns ([`perf::measure_turn`]) and reports each block
/// ([`perf::block_json`]): `{remote, T, long, memory: {childPssKb, mainPssKb}}`. `memory` is read
/// after the turns T: the child's PSS is its own report (`IRuntime.memory`, hostile, for the perf
/// record only; -1 in process), the main process's is `Debug.getMemoryInfo`'s.
fn turn_times(core: &Core, a: TurnTimesArgs) -> Result<Value, String> {
    use crate::perf::{block_json, perf_conversation, probe_config, run_turns, TurnSpec};
    if a.turns == 0 || a.chunks < 2 {
        return Err("turnTimes: turns must be at least 1 and chunks at least 2".into());
    }
    let remote = core.runtimes.remote_selected();
    let mock = MOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mock = mock.as_ref().ok_or("the mock is not running")?;
    let dir = std::env::temp_dir().join("perf-turns");
    let cfg = probe_config(&dir, core.mock_origin.as_deref(), core.runtimes.clone())?;
    let stats = core.runtimes.stats().clone();
    let t_spec = TurnSpec {
        first: a.chunks,
        closing: a.chunks / 2,
        gap_ms: a.gap_ms,
    };
    let long_spec = TurnSpec {
        first: a.long_chunks,
        closing: 0,
        gap_ms: a.gap_ms,
    };
    let out = core.rt.block_on(async {
        let agent = Agent::start(cfg).await.map_err(|e| e.to_string())?;
        let res = async {
            let conversation = perf_conversation(&agent).await?;
            let t = run_turns(&agent, mock, &stats, &conversation, "t", t_spec, a.turns).await?;
            let (child, main) = core.bridge.runtime_memory()?;
            let long = if a.long_chunks > 0 {
                run_turns(&agent, mock, &stats, &conversation, "l", long_spec, a.turns).await?
            } else {
                Vec::new()
            };
            Ok::<_, String>(json!({
                "remote": remote,
                "T": block_json(&t, remote),
                "long": block_json(&long, remote),
                "memory": { "childPssKb": if remote { child } else { -1 }, "mainPssKb": main },
            }))
        }
        .await;
        let closed = agent.close().await.map_err(|e| format!("close: {e}"));
        let out = res?;
        closed?;
        Ok::<_, String>(out)
    })?;
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        log::warn!("turnTimes: {}: {e}", dir.display());
    }
    Ok(out)
}

/// `killRuntimeChild {midTurn}` (Phase 4 Task 11, M5; needs the isolated runtime, the default): a
/// fresh scratch agent in `$TMPDIR/split-kill` on the isolated runtime kills its child
/// (`RemoteFactory::kill_runtime_child`: closes the pipe, unbinds the service), either mid-turn
/// (a stalled mock reply, committed, with the runtime busy in a 1.5 s JS loop) or with nothing in
/// flight after a turn. `{midTurn, before, after, reopenedMs, firstPid, secondPid, busy?}`:
/// `before` and `after` are `Agent::restart_count` around the kill. Mid-turn, `reopenedMs` is
/// from the kill to the in-flight turn returning `RuntimeRestarted` (the Harness reopened in a
/// fresh child); idle, from the kill to the fresh child the agent started on its own, with no
/// call (Task 12: the death signal), after which the next call must just work.
/// The pids are the children's own reports (test evidence only).
fn kill_runtime_child(core: &Core, a: KillArgs) -> Result<Value, String> {
    use crate::agent::AgentError;
    use crate::perf::{perf_conversation, probe_config};
    use std::time::{Duration, Instant};
    if !core.runtimes.remote_selected() {
        return Err(
            "killRuntimeChild: needs the isolated runtime (selectRuntime chose in process)".into(),
        );
    }
    let factory = core.runtimes.remote().clone();
    let mock = MOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mock = mock.as_ref().ok_or("the mock is not running")?;
    let dir = std::env::temp_dir().join("split-kill");
    let cfg = probe_config(&dir, core.mock_origin.as_deref(), core.runtimes.clone())?;
    let s = |e: AgentError| e.to_string();
    let out = core.rt.block_on(async {
        let agent = Arc::new(Agent::start(cfg).await.map_err(s)?);
        let res = async {
            let conversation = perf_conversation(&agent).await?;
            let mut busy = None;
            let (before, first, reopened) = if a.mid_turn {
                let served = mock.served();
                mock.arm_stall_for(Duration::from_secs(60));
                let turn = {
                    let agent = agent.clone();
                    let conversation = conversation.clone();
                    let text = format!("{} split kill", test_support::mock_provider::STALL_MARKER);
                    tokio::spawn(async move {
                        agent.submit(&text, "kill-mid", Some(&conversation)).await
                    })
                };
                let wait = Instant::now() + Duration::from_secs(20);
                while mock.served() == served {
                    if Instant::now() > wait {
                        return Err("the stalled turn never reached the mock".to_string());
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                // Past Durable's partial interval, so the stream so far is committed.
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let before = agent.restart_count().await.map_err(s)?;
                let first = factory.last_pid();
                let looping = {
                    let agent = agent.clone();
                    tokio::spawn(async move {
                        agent
                            .debug_eval(
                                "const t = Date.now();
while (Date.now() - t < 1500) {}
return 0;",
                            )
                            .await
                    })
                };
                // The loop holds the child's engine thread when the kill comes.
                tokio::time::sleep(Duration::from_millis(300)).await;
                let kill_at = Instant::now();
                if !factory.kill_runtime_child() {
                    return Err("no runtime child to kill".to_string());
                }
                let found = tokio::time::timeout(Duration::from_secs(30), turn)
                    .await
                    .map_err(|_| "the in-flight turn did not end within 30 s".to_string())?
                    .map_err(|e| e.to_string())?;
                let reopened = kill_at.elapsed();
                busy = Some(format!("{:?}", looping.await.map_err(|e| e.to_string())?));
                mock.release_stall();
                if !matches!(found, Err(AgentError::RuntimeRestarted)) {
                    return Err(format!(
                        "the call that found the child dead returned {:?}, not RuntimeRestarted",
                        found.map(|_| ())
                    ));
                }
                (before, first, reopened)
            } else {
                agent
                    .submit("split kill idle", "kill-idle", Some(&conversation))
                    .await
                    .map_err(s)?;
                let before = agent.restart_count().await.map_err(s)?;
                let first = factory.last_pid();
                let kill_at = Instant::now();
                if !factory.kill_runtime_child() {
                    return Err("no runtime child to kill".to_string());
                }
                // No call: the agent notices the death and starts a fresh child itself.
                let wait = Instant::now() + Duration::from_secs(20);
                while factory.last_pid().is_none_or(|p| Some(p) == first) {
                    if Instant::now() > wait {
                        return Err("no fresh child within 20 s of an idle death".to_string());
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let reopened = kill_at.elapsed();
                // The next call reaches the fresh runtime: nothing to report.
                if let Err(e) = agent.restart_count().await {
                    return Err(format!(
                        "the first call after the idle death returned {e:?}"
                    ));
                }
                (before, first, reopened)
            };
            let second = factory.last_pid();
            let after = agent.restart_count().await.map_err(s)?;
            if a.mid_turn {
                agent.resume().await.map_err(s)?;
            }
            Ok(json!({
                "midTurn": a.mid_turn,
                "before": before,
                "after": after,
                "reopenedMs": reopened.as_secs_f64() * 1000.0,
                "firstPid": first,
                "secondPid": second,
                "busy": busy,
            }))
        }
        .await;
        mock.release_stall();
        let agent = Arc::into_inner(agent).ok_or("the scenario still holds the agent")?;
        let closed = agent.close().await.map_err(|e| format!("close: {e}"));
        let out = res?;
        closed?;
        Ok::<_, String>(out)
    })?;
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        log::warn!("killRuntimeChild: {}: {e}", dir.display());
    }
    Ok(out)
}

/// The median of `xs` (the mean of the middle two for an even count); `xs` is not empty.
fn median(xs: &[f64]) -> f64 {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        (v[m - 1] + v[m]) / 2.0
    }
}

/// `App::submit(text)`, then the transcript: `{"outcome", "transcript": [[role, text]]}`.
fn turn(core: &Core, text: &str) -> Result<Value, String> {
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).map_err(|e| e.to_string())?;
    let request_id: String = id.iter().map(|b| format!("{b:02x}")).collect();
    core.rt.block_on(async {
        let outcome = match core.app.submit(text, &request_id).await {
            Ok(SubmitOutcome::Answered) => "answered",
            Ok(SubmitOutcome::Parked) => "parked",
            Ok(SubmitOutcome::Dropped) => "dropped",
            Ok(SubmitOutcome::Withdrawn) => "withdrawn",
            Ok(SubmitOutcome::Interrupted) => "interrupted",
            Err(e) => return Err(e.to_string()),
        };
        let transcript = core
            .app
            .with_agent(async |agent: &Agent| agent.transcript().await)
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        Ok(json!({ "outcome": outcome, "transcript": transcript }))
    })
}

/// `render_ui`'s parse on Express inputs up to 32 KiB (its `MAX_UI_INPUT`), timed in the runtime
/// (`debugCompileUi`) and around the call: `{"cases": [{name, bytes, jsMs, callMs, messages |
/// error}]}`. Cases: `text`, one `Text` holding a 32 KiB string; `components_16k` and
/// `components`, a `Column` of `Text` components filling 16 and 32 KiB. Measured against the
/// runtime's 2 s CPU slice.
fn render_ui_probe(core: &Core) -> Result<Value, String> {
    const MAX: usize = 32 * 1024;
    let head = "<a2ui>\nsurface(\"big\")\n";
    let tail = "</a2ui>";
    let text = format!(
        "{head}root = Text(\"{}\")\n{tail}",
        "x".repeat(MAX - head.len() - tail.len() - 20)
    );
    // A `Column` of `Text` components filling `max` bytes.
    let components = |max: usize| {
        let mut items = String::new();
        let mut ids = Vec::new();
        for i in 0.. {
            let line = format!("t{i} = Text(\"item {i}\")\n");
            // Room for the root line: about 6 bytes per child id.
            if head.len() + items.len() + line.len() + (ids.len() + 1) * 7 + 32 + tail.len() > max {
                break;
            }
            items.push_str(&line);
            ids.push(format!("t{i}"));
        }
        format!("{head}root = Column([{}])\n{items}{tail}", ids.join(", "))
    };
    let inputs = [
        ("text", text),
        ("components_16k", components(16 * 1024)),
        ("components", components(MAX)),
    ];
    let cases = with_probe_agent(core, "render-ui-probe", async |agent| {
        let mut cases = Vec::new();
        for (name, ui) in inputs {
            let bytes = ui.len();
            let args = json!([ui]).to_string();
            let t0 = std::time::Instant::now();
            let out = agent.debug_call(MODULE_NAME, "debugCompileUi", &args).await;
            let call_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let v: Value = match out {
                Ok(out) => serde_json::from_str(&out).map_err(|e| e.to_string())?,
                Err(e) => json!({ "error": e.to_string() }),
            };
            let mut case =
                json!({ "name": name, "bytes": bytes, "jsMs": v["ms"], "callMs": call_ms });
            for k in ["messages", "error"] {
                if !v[k].is_null() {
                    case[k] = v[k].clone();
                }
            }
            cases.push(case);
        }
        Ok(cases)
    })?;
    Ok(json!({ "cases": cases }))
}

/// P9 (2026-12-03 Task 4): what `render_ui` costs with earlier renders in its conversation:
/// the canvas rebuild from `renders` earlier renders of about 64 KiB of dense components each
/// (wall time, its pauses for new CPU slices included), then a 32 KiB dense parse against it
/// (`debugRenderHistoryProbe`): `{"cases": [{renders, bytes, rebuildMs, parseMs, callMs,
/// error?}]}` for 0, 1, 2, 4 and 8 renders (up to 512 KiB). `RENDER_HISTORY_BYTES` is set from
/// it: rebuild plus parse about 1 s on the device.
fn render_history_probe(core: &Core) -> Result<Value, String> {
    let cases = with_probe_agent(core, "render-history-probe", async |agent| {
        let mut cases = Vec::new();
        for renders in [0, 1, 2, 4, 8] {
            let t0 = std::time::Instant::now();
            let out = agent
                .debug_call(
                    MODULE_NAME,
                    "debugRenderHistoryProbe",
                    &json!([renders]).to_string(),
                )
                .await;
            let call_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let mut case: Value = match out {
                Ok(out) => serde_json::from_str(&out).map_err(|e| e.to_string())?,
                Err(e) => json!({ "renders": renders, "error": e.to_string() }),
            };
            case["callMs"] = json!(call_ms);
            let failed = case.get("error").is_some();
            cases.push(case);
            // A trip poisons the runtime: the later cases would only repeat it.
            if failed {
                break;
            }
        }
        Ok(cases)
    })?;
    Ok(json!({ "cases": cases }))
}

/// Runs `f` on an agent of its own in a fresh `<temp>/<name>`, as `boot_times` starts one (the
/// app's may have no key; suite `perf`), closed and removed after.
fn with_probe_agent<T>(
    core: &Core,
    name: &str,
    f: impl AsyncFnOnce(&Agent) -> Result<T, String>,
) -> Result<T, String> {
    let dir = std::env::temp_dir().join(name);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let cipher: Arc<dyn SecretCipher> = Arc::new(
        FileKeyCipher::open_or_create(&dir.join("keys"), &PlainKey).map_err(|e| e.to_string())?,
    );
    let mut cfg = AgentConfig::new(dir.clone(), cipher.clone());
    // The app's own runtime factory (the isolated `RuntimeService` unless `selectRuntime`
    // chose otherwise): the desktop default cannot spawn on Android.
    cfg.runtime_factory = core.runtimes.clone();
    // PiDroid's JavaScript builds in the isolated `ConvertService`, as the app's own start does.
    cfg.converter = core.bridge.clone();
    if let Some(to) = &core.mock_origin {
        cfg.origin_rewrites = builtin_mock_rewrites(to);
    }
    store_test_key(&dir, cipher)?;
    let out = core.rt.block_on(async {
        let agent = Agent::start(cfg).await.map_err(|e| e.to_string())?;
        let out = f(&agent).await;
        agent.close().await.map_err(|e| format!("close: {e}"))?;
        out
    })?;
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        log::warn!("{name}: {}: {e}", dir.display());
    }
    Ok(out)
}

/// The bundle's module name (`agent.rs` `MODULE`).
const MODULE_NAME: &str = "agent";

/// A conversation for the self-tests' turns: with none shown (a fresh install has no default
/// model and shows none, spec C5), a new one on the first model pi-ai lists for the row
/// `Native.setProviderKey` keys ([`crate::ui::providers::interim_provider`]), at its first
/// thinking level, opened; no default is stored. `{"conversationId", "created"}`.
fn ensure_conversation(core: &Core) -> Result<Value, String> {
    core.rt.block_on(async {
        let shown = core
            .app
            .with_agent(async |agent: &Agent| agent.selected_conversation())
            .await
            .map_err(|e| e.to_string())?;
        if let Some(id) = core.app.submit_target().or(shown) {
            return Ok(json!({ "conversationId": id, "created": false }));
        }
        let row = crate::ui::providers::interim_provider().ok_or("no built-in provider ships")?;
        let models = core.app.models().await.map_err(|e| e.to_string())?;
        let model = models
            .iter()
            .find(|m| m.provider == row.id)
            .ok_or_else(|| format!("no model of {} is listed", row.id))?;
        let level = model
            .thinking_levels
            .first()
            .ok_or_else(|| format!("{} has no thinking level", model.id))?;
        let choice = crate::models::AgentChoice {
            provider: row.id.to_owned(),
            model_id: model.id.clone(),
            thinking_level: level.clone(),
        };
        let id = core
            .app
            .new_conversation(Some(choice))
            .await
            .map_err(|e| e.to_string())?;
        Ok(json!({ "conversationId": id, "created": true }))
    })
}

/// The update test's sealed secret (G17): its name and value, and the one origin it is bound to.
const SEED_SECRET: &str = "update-check";
const SEED_SECRET_VALUE: &str = "update-check-not-a-real-key";
const SEED_SECRET_ORIGIN: &str = "https://update-check.example";
/// The update test's grant: `fs:/files:read` on this prefix, scope `Always`.
const SEED_GRANT_VERB: &str = "read";
const SEED_GRANT_PATH: &str = "/fs/files/update-check";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedArgs {
    title: String,
}

/// `mockSeedConversation {title}` (the update test, G17): a new conversation on the keyed row's
/// model (as [`ensure_conversation`] picks it) titled `title`, the sealed secret
/// [`SEED_SECRET`] and an `Always` grant of [`SEED_GRANT_VERB`] on [`SEED_GRANT_PATH`].
/// Needs the running agent (the self-test stores the test key first). Returns
/// `{conversationId, grantId}`.
fn seed_conversation(core: &Core, a: SeedArgs) -> Result<Value, String> {
    let id = core.rt.block_on(async {
        let row = crate::ui::providers::interim_provider().ok_or("no built-in provider ships")?;
        let models = core.app.models().await.map_err(|e| e.to_string())?;
        let model = models
            .iter()
            .find(|m| m.provider == row.id)
            .ok_or_else(|| format!("no model of {} is listed", row.id))?;
        let level = model
            .thinking_levels
            .first()
            .ok_or_else(|| format!("{} has no thinking level", model.id))?;
        let choice = crate::models::AgentChoice {
            provider: row.id.to_owned(),
            model_id: model.id.clone(),
            thinking_level: level.clone(),
        };
        let id = core
            .app
            .new_conversation(Some(choice))
            .await
            .map_err(|e| e.to_string())?;
        core.app
            .set_conversation_meta(&id, Some(a.title.clone()), None, None)
            .await
            .map_err(|e| e.to_string())?;
        let binding = crate::egress::SecretBinding {
            name: SEED_SECRET.into(),
            origins: vec![SEED_SECRET_ORIGIN.into()],
            auths: vec![crate::egress::AuthSlot {
                user: None,
                header: "x-api-key".into(),
                prefix: String::new(),
            }],
            method: "api_key".into(),
        };
        core.app
            .with_agent(async |agent: &Agent| agent.secrets().set(binding, SEED_SECRET_VALUE))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(id)
    })?;
    let grant = grant_always(
        core,
        GrantArgs {
            verb: SEED_GRANT_VERB.into(),
            path: SEED_GRANT_PATH.into(),
        },
    )?;
    Ok(json!({ "conversationId": id, "grantId": grant["id"] }))
}

/// `mockSeedReadBack {title}` (the update test, after the update): `{titles, conversation,
/// secret, grant, status}`: the conversation list's titles, whether one is `title`, whether
/// [`SEED_SECRET`] opens to its value (the Keystore-wrapped data key crossed the update), and
/// whether the seeded grant is in force. Needs the running agent.
fn seed_read_back(core: &Core, a: SeedArgs) -> Result<Value, String> {
    let titles: Vec<String> = core
        .app
        .watch_conversations()
        .borrow()
        .iter()
        .map(|c| c.title.clone())
        .collect();
    let secret = core
        .rt
        .block_on(
            core.app
                .with_agent(async |agent: &Agent| agent.secrets().debug_value(SEED_SECRET)),
        )
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("opening {SEED_SECRET}: {e}"))?;
    let grants = core
        .rt
        .block_on(core.app.grants())
        .map_err(|e| e.to_string())?;
    let grant = grants
        .iter()
        .any(|g| g.path == SEED_GRANT_PATH && g.scope == "always" && g.mode == "allow");
    Ok(json!({
        "conversation": titles.iter().any(|t| *t == a.title),
        "titles": titles,
        "secret": secret.as_deref() == Some(SEED_SECRET_VALUE),
        "grant": grant,
        "status": serde_json::from_str::<Value>(&status_json(&core.app, &core.app.status()))
            .map_err(|e| e.to_string())?,
    }))
}

/// The running agent's transcript: `{"transcript": [[role, text]]}`.
fn transcript(core: &Core) -> Result<Value, String> {
    let transcript = core
        .rt
        .block_on(
            core.app
                .with_agent(async |agent: &Agent| agent.transcript().await),
        )
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    Ok(json!({ "transcript": transcript }))
}

/// An allow grant of `verb` on resource path `path`, prefix, scope `Always` (Q8).
fn grant_always(core: &Core, a: GrantArgs) -> Result<Value, String> {
    let verb = Verb::parse(&a.verb).ok_or_else(|| format!("unknown verb {:?}", a.verb))?;
    let path = path::parse(&a.path).map_err(|e| e.0)?;
    let spec = GrantSpec {
        verb,
        path,
        matching: Match::Prefix,
        mode: Mode::Allow,
        scope: GrantScope::Always,
        conversation: None,
        label: None,
    };
    let id = core
        .rt
        .block_on(core.app.grant(spec))
        .map_err(|e| e.to_string())?;
    Ok(json!({ "id": id }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelArgs {
    conversation_id: String,
    model_id: String,
}

/// `configureModelUnchecked {conversationId, modelId}`: sets the conversation's stored model to
/// `modelId` unchecked (the runtime's `debugConfigureModel`), as a model pi-ai later dropped
/// would be (the UI journey `model_unavailable_requires_pick`). Returns `{}`.
fn configure_model_unchecked(core: &Core, a: ModelArgs) -> Result<Value, String> {
    let args = json!([a.conversation_id, a.model_id]).to_string();
    core.rt
        .block_on(core.app.with_agent(async |agent| {
            agent
                .debug_call("agent", "debugConfigureModel", &args)
                .await
        }))
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    Ok(json!({}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SkillArgs {
    dir: String,
    name: String,
    skill_md: String,
}

/// `seedSkill {dir, name, skillMd}` (plan 2d Task 4, journey J28): writes `skillMd` as
/// `/files/skills/<dir>/SKILL.md` (straight to disk, as a file manager would), approves the
/// directory as it is now (`debug_approve_skill`, as the review screen will), and waits up to
/// 20 s until Settings lists skill `name` as on (the `skills` built-in rescans on its watch).
/// Returns `{"hash"}`.
fn seed_skill(core: &Core, a: SkillArgs) -> Result<Value, String> {
    if !crate::ext::snapshot::is_segment(&a.dir) {
        return Err(format!("seedSkill: bad directory {:?}", a.dir));
    }
    let dir = core
        .app
        .cfg
        .agent
        .data_dir
        .join("vfs/files/skills")
        .join(&a.dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join("SKILL.md"), a.skill_md.as_bytes())
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let hash = core
        .rt
        .block_on(core.app.debug_approve_skill(&format!("user/{}", a.dir)))
        .map_err(|e| e.to_string())?;
    let mut rx = core.app.watch_skills();
    let on = core.rt.block_on(async {
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            rx.wait_for(|l| {
                l.iter()
                    .any(|s| s.name == a.name && s.source == "user" && s.state == "on")
            }),
        )
        .await
        .is_ok_and(|r| r.is_ok())
    });
    if !on {
        return Err(format!("seedSkill: {} is not listed as on", a.name));
    }
    Ok(json!({ "hash": crate::skills::hex(&hash) }))
}

/// The running agent's pending approvals, oldest first: `{"approvals":[{"id","taskId","tool"}]}`.
fn pending(core: &Core) -> Result<Value, String> {
    let list = match core.rt.block_on(core.app.pending_approvals()) {
        Ok(list) => list,
        // Closed while it waits on the user (`crate::app` "Waiting on the user"): read the
        // policy store as an offline broker does, without reopening it.
        Err(AppError::NotRunning(_)) if core.app.debug_suspended() => {
            let path = core.app.cfg.agent.data_dir.join("policy/policy.db");
            let store = PolicyStore::open(&path).map_err(|e| e.to_string())?;
            Broker::new(store, Defaults::default(), Arc::new(SystemClock))
                .pending()
                .map_err(|e| e.to_string())?
        }
        Err(e) => return Err(e.to_string()),
    };
    let approvals: Vec<Value> = list
        .iter()
        .map(|p| json!({ "id": p.id.0, "taskId": p.task_id, "tool": p.tool }))
        .collect();
    Ok(json!({ "approvals": approvals }))
}

/// Host function `fn` of the running agent, called with `args` (and `data` as buffer 0) as JS
/// would: `{"ok": <result>, "bufs": [<text>]}` (each returned buffer as lossy UTF-8), or
/// `{"error": "<Code>: <detail>"}` for the error JS would see.
fn vfs(core: &Core, a: VfsArgs) -> Result<Value, String> {
    let msg = Message {
        json: a.args.to_string(),
        bufs: a.data.map(String::into_bytes).into_iter().collect(),
    };
    let name = a.name;
    let out = core
        .rt
        .block_on(
            core.app
                .with_agent(async |agent: &Agent| agent.debug_host_call(&name, msg).await),
        )
        .map_err(|e| e.to_string())?;
    Ok(match out {
        Ok(m) => {
            let bufs: Vec<String> = m
                .bufs
                .iter()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .collect();
            json!({
                "ok": serde_json::from_str::<Value>(&m.json).unwrap_or(Value::String(m.json)),
                "bufs": bufs,
            })
        }
        Err(e) => json!({ "error": e }),
    })
}

/// Journey `set_aside_retry`: sets generation `generation` aside with `reason`, as a failed start or an update would,
/// and makes the original code the active one if it was that generation. `{}`.
fn source_set_aside(core: &Core, args: &Value) -> Result<Value, String> {
    use crate::jsbuild::GenerationStore;
    let fail = |e: String| format!("sourceSetAside: {e}");
    let id = args["generation"]
        .as_u64()
        .ok_or_else(|| fail("no generation".into()))?;
    let reason = args["reason"]
        .as_str()
        .ok_or_else(|| fail("no reason".into()))?;
    let store =
        GenerationStore::open(&core.app.cfg.agent.data_dir).map_err(|e| fail(e.to_string()))?;
    let active = store.active_generation() == Some(id);
    store.park(id, reason).map_err(|e| fail(e.to_string()))?;
    if active {
        store.activate(None).map_err(|e| fail(e.to_string()))?;
    }
    Ok(json!({}))
}

/// The text `sourceLoopInstall` appends to `src/host.ts`: a loop at load. It is the only code the op can install, and
/// its name is in a test-hooks library only (`scripts/release-check.sh` looks for it).
const LOOP_AT_LOAD: &str = "\n// pidroid-journey-loop-at-load\nfor (;;) {}\n";

/// Journey `looping_edit_watchdog`'s smoke-gate skip: installs ONE fixed generation, the base's
/// `src/host.ts` with a loop at load appended, as the active generation, with no proposal, no card, no candidate build
/// and no smoke suite. A change that loops at load never passes the smoke gate, so no approved change can be of this
/// kind; the boot watchdog is for the one that slips through, and this is the way to make one. It takes no arguments, so
/// it cannot install anything else, and it is in a test-hooks library only: the release library has neither this op nor
/// the marker (`scripts/release-check.sh`). Refused while a generation is active (roll back to the original code first).
/// `{"generation": <id>}`.
fn source_loop_install(core: &Core) -> Result<Value, String> {
    use crate::jsbuild::overlay::{hex_sha256, Overlay, OverlayEntry};
    use crate::jsbuild::{GenMeta, GenerationStore};
    const FILE: &str = "src/host.ts";
    let root = core.app.cfg.agent.data_dir.clone();
    let base =
        crate::jsbuild::install_base(&root).map_err(|e| format!("sourceLoopInstall: {e}"))?;
    let store = GenerationStore::open(&root).map_err(|e| format!("sourceLoopInstall: {e}"))?;
    if store.active_generation().is_some() {
        return Err(
            "sourceLoopInstall: a generation is active; turn on the original code first".into(),
        );
    }
    let original = std::fs::read(base.dir.join(FILE))
        .map_err(|e| format!("sourceLoopInstall: {FILE}: {e}"))?;
    let mut looping = original.clone();
    looping.extend_from_slice(LOOP_AT_LOAD.as_bytes());
    let mut overlay = Overlay::default();
    overlay.files.insert(
        FILE.to_string(),
        OverlayEntry::Edited {
            bytes: looping,
            base_hash: hex_sha256(&original),
        },
    );
    let id = store
        .install(
            &overlay,
            GenMeta {
                base_commit: base.manifest.repo_commit.clone(),
                commit: base.manifest.repo_commit.clone(),
                interface: base.manifest.interface_version,
                created_ms: SystemClock.now_ms(),
                smoke: Default::default(),
                snapshot_digest: "journey".into(),
                description: "Loops at load (journey)".into(),
                changes: Vec::new(),
            },
        )
        .map_err(|e| format!("sourceLoopInstall: {e}"))?;
    Ok(json!({ "generation": id }))
}

/// Closes the running agent and starts a new one ([`crate::app::App::shutdown`], then
/// [`crate::app::App::app_opened`]), as a process restart does for the boot watchdog, which counts every
/// `Agent::start`. Answers the app's status as `status` does: a start that fails is `{"status":"failed","error"}`,
/// not an error of the op.
fn source_restart_agent(core: &Core) -> Result<Value, String> {
    core.rt
        .block_on(async {
            core.app.shutdown().await?;
            Ok::<_, AppError>(core.app.app_opened().await)
        })
        .map_err(|e| format!("sourceRestartAgent: {e}"))?;
    // `status_json` carries a failed start's text as `error`, which the test channel reads as a failed op: it is
    // `detail` here.
    let mut v: Value = serde_json::from_str(&status_json(&core.app, &core.app.status()))
        .map_err(|e| e.to_string())?;
    if let Some(e) = v.as_object_mut().and_then(|o| o.remove("error")) {
        v["detail"] = e;
    }
    Ok(v)
}
