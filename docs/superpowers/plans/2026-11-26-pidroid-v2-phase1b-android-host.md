# PiDroid v2 Phase 1b (Android Host) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put the plan 1a Rust core inside a real Android app. That means:

- a production app module with a Kotlin `Application` that initializes the core once per process;
- the `specialUse` foreground service and the two-path waker (wakelock, in-process timer, one exact alarm, single-flight resume, user-Stop check, boot re-arm);
- the Keystore-wrapped secret key with the K1 hardening;
- `/shared` SAF mounts;
- the platform UTC offset;
- a device build without test hooks;
- the bytecode bundle;
- emulator self-tests (env and storage conformance on Android) and boot measurements.

There is no Flutter yet (plan 1c).

**Architecture:**

- **Platform-neutral first.** Every lifecycle decision lives in Rust and is tested on Linux:
  - `waker::plan` turns `(WakeState, now, paused)` into a `WakePlan`;
  - `app::App` is the per-process core. It starts the agent lazily, resumes single-flight, applies plans to a `Platform` trait and ties every handle to the agent's lifetime.

  Kotlin only carries plans out (service, wakelock, alarm) and answers upcalls (Keystore wrap/unwrap, SAF operations).
- **JNI in both directions:**
  - Kotlin calls `app.pidroid.core.Native` (production) and `app.pidroid.debug.DebugNative` (test-hooks builds only).
  - Rust calls back into one Kotlin `HostBridge` object through a cached global reference. It never uses `FindClass` from a Rust thread.
- **Emulator testing without adb.** run.cloud has no `adb shell` and no `am instrument`. Device tests are an in-app self-test runner in the debug build. It is started with a deep link (`runcloud android open-url`) and reports through logcat (`runcloud android logs`).

**Tech Stack:**

- Rust (Phase 0/1a toolchain, Rust 1.97.0), rquickjs 0.14.0, jni 0.22.4.
- Kotlin 2.4.21 with AGP 9.5.2 / Gradle 9.9.2, using framework APIs only.
- cargo-ndk 4.1.2, NDK r30.
- The run.cloud `runcloud` CLI 0.2.232.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §5, §6.1–6.4, §7.1, §7.3 (Secrets), §7.4 (VFS, export/restore), §7.9, §9, §10, §11 Phase 1 and §14.

**Inputs:**

- [Plan 1a](2026-11-25-pidroid-v2-phase1a-core-foundation.md): its Global Constraints still bind, and its "Later plans" section lists 1b.
- [Plan 1a rulings and carry-overs](2026-11-26-pidroid-v2-phase1a-rulings.md).
- [Spike 0.1 report](../spikes/2026-11-24-spike-0.1-js-host.md).
- `CLAUDE.md`: run.cloud CLI upload; the emulator is API 36; no migration code.

## Global Constraints

Every task's requirements include this section. "(proposal)" marks a value this plan chose where the spec, the ODs and earlier rulings are silent.

### Carried (still binding)

- **Plan 1a's Global Constraints apply unchanged.** That covers exact pins, boundary encoding, host error codes, the placeholder rule, SQLite lockdown, caps, capabilities and defaults, the SSRF filter, secrets and presets, budgets, the export format and VFS path rules.
- **No backwards compatibility and no migration code** (CLAUDE.md, O11). When a stored format changes, bump its version. Refuse older data with an error that says to delete the data directory. Keep one current schema.
- **Build Rust from `core/`** so `core/.cargo/config.toml` applies (`LIBSQLITE3_FLAGS` drops `load_extension`). cargo-ndk 4.1.2 ignores `--manifest-path`, so `cd core` first.
- **Feature unification.** The no-test-hooks build is `cargo test -p pidroid-core`, never `--workspace` (1a).
- **No real API keys in any test.** Tests use `test-key` against loopback mocks. Real-key runs are the owner's, on the device build.
- **No adb on run.cloud.** Upload with `npx runcloud asset push` (CLAUDE.md setup: `NODE_USE_ENV_PROXY=1`, `NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt`, `RUN_CLOUD_API_KEY=rc_dummy`). Drive the emulator with `runcloud android create/open-url/logs/terminate-app/launch-app/delete`.
- **Emulator:** Android 16, API 36, `sdk_gphone64_x86_64`. A higher minSdk fails to install and shows up as `api_origin_unavailable`.

### Android toolchain (from the spike, Ruling 11/12)

| Item | Value |
|---|---|
| AGP / Gradle / Kotlin | 9.5.2 / 9.9.2 (wrapper, SHA-256 pinned) / 2.4.21 (pinned at the root with `apply false`) |
| compileSdk / targetSdk / minSdk | 37.2 (`release(37) { minorApiLevel = 2 }`) / 37 / 36 |
| build-tools / NDK / cargo-ndk | 37.0.0 / `30.0.16248370` / 4.1.2 |
| ABIs | `arm64-v8a`, `x86_64` |
| JVM target | 17 |
| Bindgen | `BINDGEN_EXTRA_CLANG_ARGS_<triple>` with an API-21 versioned target and `LIBCLANG_PATH` from the NDK (spike README; `scripts/test.sh` already does this) |
| Runtime library dependencies | none: framework APIs only (proposal) |
| Test dependency | `junit:junit:4.13.2` (JVM unit tests only) |

### App identity and profiles (proposal)

- **Gradle root:** `android/`, app module `:app`, namespace `app.pidroid`.
- **The spike app is evolved, not kept.** `android/spike-app` moves to `android/` with `git mv` (history kept). Spike-only code (`runSpike`, the spike `MainActivity`) is deleted. `MockServer` moves to the debug source set.

| Build type | applicationId | Rust library | Contents |
|---|---|---|---|
| `debug` | `app.pidroid.debug` | `--release`, `--features test-hooks` | adds the self-test runner, `DebugNative`, `MockServer`, `TestDocumentsProvider`, conformance assets |
| `release` (the **device build**) | `app.pidroid.dev` | `--release`, no features | production code only. Signed with the debug keystore until release signing (Phase 4). Not minified in 1b. |

The `.dev` suffix lets the device build install next to the current PiDroid (`app.pidroid`, OD-10) on the owner's Pixel. Dropping it is a Phase 4 release step.

### Manifest (spec §5, §7.1)

- **Permissions:**
  - `INTERNET`
  - `FOREGROUND_SERVICE`
  - `FOREGROUND_SERVICE_SPECIAL_USE`
  - `WAKE_LOCK`
  - `USE_EXACT_ALARM`
  - `RECEIVE_BOOT_COMPLETED`
  - `POST_NOTIFICATIONS`
- **No backup or transfer:** `android:allowBackup="false"`, plus `dataExtractionRules` that exclude every domain for both `cloud-backup` and `device-transfer`. The wrapped key cannot be opened on another device. This also keeps an old copy of `secrets.sealed` from being rolled back through a backup.
- **The service** is `AgentService`, `foregroundServiceType="specialUse"`, with `PROPERTY_SPECIAL_USE_FGS_SUBTYPE` = `"Runs the user's on-device AI agent tasks while they are active or due within 2 minutes"`. It returns `START_NOT_STICKY`. Recovery is the alarm's job.
- **The restore activity** runs in its own process, `android:process=":restore"` (Task 10).

### Lifecycle values (spec §7.1, §14 "wakelock cap value")

| Name | Value | Source |
|---|---|---|
| `GRACE_MS` | 120,000 | spec: 2-minute grace window |
| `HEARTBEAT_MS` | 60,000 | spec: ~60 s heartbeat |
| `TICK` (re-apply while the service runs) | 30 s | (proposal) |
| `WAKELOCK_CAP_MS` | 600,000 | (proposal); each `acquire(cap)` is a renewal |
| Close bound before a restore | 15 s, then exit anyway | (proposal); Durable is crash-safe |

- **Alarms:** `setExactAndAllowWhileIdle(RTC_WAKEUP, …)` with one `PendingIntent` (one request code, so there is only ever one alarm). `setAlarmClock` is never used for recovery.
- **Wakelock:** one `PARTIAL_WAKE_LOCK` with tag `pidroid:agent`, not reference-counted. Every acquire and release is a `reports` row of kind `wakelock` (Diagnostics, spec §7.1).

### Secret key file and sealed format (K1 hardening, proposal)

- **Key file:** `<data>/keys/secret.key` holds `[KEY_FILE_FORMAT = 1][wrapper kind][wrapped key bytes]`.
- **Wrapper kinds:**
  - `0` = `PlainKey`: the 32 raw bytes, for Linux and tests;
  - `1` = Android Keystore: 12-byte IV, then the AES-GCM ciphertext and tag of the 32-byte key.
- **Keystore key:** alias `pidroid-secrets-wrap-v1`. AES-256 `GCM/NoPadding` with purposes ENCRYPT|DECRYPT. It requests StrongBox and falls back to TEE on `StrongBoxUnavailableException`. No user authentication, and not `unlockedDeviceRequired`, because background wakes must open secrets.
- **Each sealed entry** is `[SEAL_FORMAT = 1][12-byte nonce][ciphertext and 16-byte tag]`. The AAD stays the secret name (ruling 1b-R1).
- **The secrets file format becomes 2.** A format-1 file, a 32-byte raw key file, an unknown format byte or a wrapper kind mismatch is refused with `SecretError::Cipher`, and the message says to delete the data directory.
- **File checks:**
  - `keys/` must be a real directory (not a symlink) owned by the effective uid, with no group or other permission bits. It is created 0700.
  - `secret.key` and `secrets.sealed` are opened with `O_NOFOLLOW`. They must be regular files owned by the euid with no group or other bits. Anything else is refused, never repaired.
- **Zeroize:** add `zeroize = "=1.9.2"` (already in `Cargo.lock`) and the `aes-gcm` feature `"zeroize"`. Raw and unwrapped key bytes and opened plaintext are held in `Zeroizing`. Secret values that egress keeps for the agent's lifetime are accepted as plain `String`s.

### `/shared` (spec §7.4, proposal)

- One new mount, `/shared`. Its top-level directories are the trees the user picked, named by Kotlin (sanitized display name, made unique).
- Capability `fs:/shared:{read,write}`, both with default `ask`. Picking a tree mints an `always` allow grant on `fs:/shared:read` with target `FsPrefix("/shared/<tree>")`. Writes ask (an approval card) unless the user grants more. Forgetting a tree revokes every grant whose prefix is that tree.
- **Operations:**
  - supported: `vfs_info`, `vfs_exists`, `vfs_list`, `vfs_open_reader` (the whole file read at once, at most 32 MiB), `vfs_write` (create or replace; append is `not_supported`), `vfs_mkdir`, `vfs_remove`, `vfs_canonical`;
  - `not_supported`: `vfs_truncate`, `vfs_flush`, `vfs_rename`, `vfs_list_files`, `vfs_watch`, `vfs_temp`.
- **Path rules** are the 1a VFS rules: byte-exact names and Cf refusal. A SAF directory holding two children with the same display name gives `invalid: ambiguous name`.
- **Export and restore** skip `/shared`: it has no on-disk data, and the tree permissions belong to the device.

### Logging and self-test protocol

| Who | Logcat tag |
|---|---|
| Kotlin | `Pidroid` |
| Rust | `pidroid` (unchanged) |
| Self-tests | `PidroidTest` |

- **Self-test lines:**
  - `PASS <name> (<ms> ms)`
  - `FAIL <name>: <reason>`
  - `SKIP <name>: <reason>`
  - last: `SELFTEST DONE passed=<n> failed=<m>`
- **Deep link (debug only):** `pidroid-debug://selftest/<suite>`, where `<suite>` is `all` or a suite name.
- **Continuation:** a test that kills the process stores its state in `filesDir/selftest/pending.json`. The debug `Application` resumes it at the next process start.

## Review Focus

These five conditions are implied by the spec but untested by the tasks as first drawn. Each now has a test in the task that owns the code.

1. **Two wakes at once.** An alarm fires while a resume started by the app opening is still running. Exactly one `Agent::resume` runs, and the plan is still applied. *Task 3: `wake_is_single_flight`.*
2. **A process start with no provider key.** This happens on a fresh install, or when an alarm survives a key removal. The app reports `MissingKey`, applies an all-off plan (no service, no wakelock, no alarm) and never loops. *Task 3: `start_without_key_disarms`.*
3. **The Keystore entry is gone but the data stays** (credentials cleared, or a device restored from a backup made elsewhere). Init fails with a clear `Failed` status that names the key file. The key file and `secrets.sealed` stay byte-identical: nothing is replaced. *Task 1: `unwrap_failure_keeps_key_file`; Task 7 self-test `keystore_alias_missing`.*
4. **The time zone or DST offset changes during a budget day.** The local day follows the new offset at the next check. *Task 3: `offset_clock_moves_local_day`.*
5. **A SAF tree with duplicate display names, or a document deleted outside the app.** The duplicate is refused `invalid` (never the "first match"). A vanished file is `not_found`, and nothing escapes the tree. *Task 4: `shared_ambiguous_and_missing` (Linux, `DirSharedFs` with a duplicate hook); Task 9 self-test `saf_duplicate_names`.*

---

## File structure

**`core/pidroid-core/src/`:**

| Path | Contents |
|---|---|
| `secrets/cipher.rs` | `KeyWrapper`, `PlainKey`, `FileKeyCipher` over the versioned key file (Task 1) |
| `secrets/file.rs` | format 2, `O_NOFOLLOW` and mode checks (Task 1) |
| `agent.rs` | wake reports, `close_timeout`, `AgentConfig: Clone`, `shared`, bytecode boot (Tasks 2, 4, 5) |
| `broker/clock.rs` | `OffsetClock` (Task 3) |
| `waker.rs` | `WakePlan`, `plan`, `Platform`, `RecordingPlatform` (Task 3) |
| `app.rs` | `App`, `AppConfig`, `AppStatus`, `AppError` (Task 3) |
| `vfs/shared.rs` | `SharedFs`, `SharedStat`, `SharedEntry`, `DirSharedFs` (Task 4) |
| `conformance.rs` | test-hooks only: shared env and storage conformance runners and checks (Task 7) |
| `jni/mod.rs`, `jni/bridge.rs`, `jni/debug.rs` | replace `jni.rs` (Tasks 6, 7) |
| `build.rs` | bytecode compile (Task 5) |

**`android/`:**

| Path | Contents |
|---|---|
| `settings.gradle.kts`, `build.gradle.kts`, `gradlew`, `gradle/` | moved from `spike-app` (Task 6) |
| `app/build.gradle.kts` | build types, the Rust build tasks, debug assets (Task 6) |
| `app/src/main/AndroidManifest.xml`, `res/xml/data_extraction_rules.xml` | Tasks 6, 8, 9, 10 |
| `app/src/main/java/app/pidroid/PidroidApp.kt`, `MainActivity.kt` | Task 6 |
| `app/src/main/java/app/pidroid/core/{Native,HostBridge,Core,KeystoreWrapper}.kt` | Task 6 |
| `app/src/main/java/app/pidroid/lifecycle/{AgentService,Waker,PlatformReceiver,UserStop}.kt` | Task 8 |
| `app/src/main/java/app/pidroid/shared/{SafTrees,SafFs}.kt` | Task 9 |
| `app/src/main/java/app/pidroid/restore/RestoreActivity.kt` | Task 10 |
| `app/src/{debug,release}/java/app/pidroid/DebugHooks.kt` | the debug implementation and the release no-op (Task 6) |
| `app/src/debug/java/app/pidroid/debug/{DebugNative,SelfTest,SelfTestActivity,MockServer,TestDocumentsProvider}.kt` | Tasks 7, 9 |
| `app/src/test/java/app/pidroid/…` | JVM unit tests (Task 8) |

**Scripts:**

- `scripts/build-android-libs.sh` (Task 6)
- `scripts/emulator-selftest.sh` (Task 7)
- `scripts/test.sh` (Task 6 adds the Gradle step)

**Docs:**

- `android/README.md` (Task 6)
- `docs/perf/2026-11-26-phase1b-boot.md` (Task 11)

---

### Task 1: Keystore-ready key file cipher (K1 hardening)

**Files:**
- Modify:
  - `core/pidroid-core/src/secrets/{cipher.rs,file.rs,mod.rs}`;
  - `core/Cargo.toml` (`zeroize`; the `aes-gcm` feature `"zeroize"`), `core/pidroid-core/Cargo.toml`;
  - every `FileKeyCipher::open_or_create` call site (`pidroid-cli/src/main.rs`, `jni.rs`, `tests/common/mod.rs`);
  - `datadir.rs` (layout doc).
- Test: `core/pidroid-core/tests/secrets.rs`

**Interfaces:**
- Consumes: `SecretCipher`, `SecretError`, `SecretStore` (1a 12a/R3).
- Produces:

```rust
pub trait KeyWrapper: Send + Sync {
    fn kind(&self) -> u8;                                                    // stored in the key file
    fn wrap(&self, key: &[u8]) -> Result<Vec<u8>, SecretError>;
    fn unwrap(&self, wrapped: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, SecretError>;
}
pub struct PlainKey;                                                         // kind 0
pub const KEY_FILE_FORMAT: u8 = 1; pub const SEAL_FORMAT: u8 = 1;
impl FileKeyCipher { pub fn open_or_create(keys_dir: &Path, wrapper: &dyn KeyWrapper) -> Result<Self, SecretError>; }
// SecretCipher::open now returns Result<Zeroizing<Vec<u8>>, SecretError>
```

- [ ] **Step 1: Write the failing tests** in `secrets.rs`. A test wrapper `XorWrapper` (kind 9) XORs with `0x5a`; `FailingWrapper` (kind 9) fails `unwrap`.
  - `key_file_format`: after `open_or_create(dir, &PlainKey)`, `secret.key` is 34 bytes starting `[1, 0]`, mode 0600, and `keys/` is 0700.
  - `wrapped_key_roundtrip`: with `XorWrapper`, bytes 2.. of the file are not the key. A secret `set` through one cipher instance reads back through a fresh instance opened with `XorWrapper`.
  - `old_raw_key_refused`: a 32-byte raw `secret.key` gives `Cipher` with a message containing `delete the data directory`. The file is unchanged.
  - `wrapper_kind_mismatch_refused`: created with `PlainKey`, opened with `XorWrapper`, gives `Cipher`.
  - `unwrap_failure_keeps_key_file` (Review Focus 3): created with `XorWrapper`, opened with `FailingWrapper`, gives `Err`. `secret.key` and `secrets.sealed` are byte-identical before and after.
  - `unsafe_modes_refused`: each of these gives `Cipher` and changes nothing: `keys/` chmod 0755; `secret.key` chmod 0644; `secret.key` replaced by a symlink to a valid key file; `secrets.sealed` replaced by a symlink.
  - `sealed_format_byte`: a stored entry base64-decodes to bytes starting with `1`. Rewriting the first byte to `2` makes `bindings_with_values` fail with `Cipher`.
  - `secrets_file_format_2`: the file holds `"format":2`. A hand-written `{"format":1,"secrets":{}}` is refused with `delete the data directory`.
  - Keep the existing `sealed_at_rest`, `aad_binds_name`, `secrets_file_mode`, `stale_temp_ignored` and `remove_and_replace`, updated to the new `open_or_create`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test secrets`. Expected: FAIL (compile errors on the new signatures).
- [ ] **Step 3: Implement it.**
  - The key file is created with `create_new | O_NOFOLLOW`, mode 0600, and synced. As now, a 0-byte file left by a crash is replaced, and any other bad file is refused.
  - The checks use `fstat` on the opened fd (`std::os::unix::fs::MetadataExt::{uid, mode}`) against `libc::geteuid()`.
  - Update the module docs: replace the "rollback is left to plan 1b" note with the backup ruling in the Manifest constraints.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS (CLI and agent tests use `PlainKey` through `test_cipher`).
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: versioned, wrapper-aware key file and sealed format with permission checks and zeroize (K1)"`.

### Task 2: Wake reports from the runtime and a bounded `Agent::close`

**Files:**
- Modify:
  - `runtime-js/src/harness-adapter.ts` (`onWake` reports; test-only `debugHangClose`);
  - `core/pidroid-core/src/agent.rs`.
- Test:
  - `core/pidroid-core/tests/agent_lifecycle.rs`, `tests/fixtures/host_table.txt` (adds `wake_changed`);
  - every test that builds an `AgentConfig` literally (none should; they use `AgentConfig::new`).

**Interfaces:**
- Consumes: `WakeState`, `Agent::resume`, `Agent::close` (1a).
- Produces:

```rust
#[derive(Clone)] pub struct AgentConfig { /* + */ pub close_timeout: Duration /* default 10 s, was SHUTDOWN_TIMEOUT in close() */ }
impl Agent { pub fn wake_state(&self) -> tokio::sync::watch::Receiver<WakeState>; }   // initial {active:false, at_ms:None}
// host fn "wake_changed" {active: bool, at: number|null} -> {} ; Agent::resume's result is also sent
```

- [ ] **Step 1: Write the failing tests** (`agent_lifecycle.rs`):
  - `wake_reported_during_turn`: collect every value of `wake_state()` from a spawned task. Submit a turn against the hello mock with one `Step::Sleep(500 ms)` before the first chunk. The values include `active: true`, and the last is `{active:false, at_ms:None}`.
  - `parked_turn_reports_inactive`: with the `anthropic_tool_write.sse` approval fixture, the turn parks. The latest value is `active: false`.
  - `close_timeout_releases_dir`: set `close_timeout` to 1 s, then `debug_call("agent","debugHangClose","[]")`. `close()` returns `Err(AgentError::CloseTimeout(_))` within 6 s, and `DataDir::open(root)` then succeeds.
  - `host_table` (1a 13b) now expects `wake_changed`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test agent_lifecycle`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `onWake` calls `void hostCall("wake_changed", {active, at: at ?? null}).catch(() => {})`.
  - `Settings` holds the `watch::Sender`. `build_parts` installs `wake_changed`. The report is a hint from the untrusted runtime: it only steers scheduling.
  - `debugHangClose` (a test-only export, like `debugToolResults`) makes the next `close()` await a never-settling promise.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: runtime wake reports and a configurable close timeout"`.

### Task 3: The per-process `App`, the wake plan and the platform clock

**Files:**
- Create: `core/pidroid-core/src/{waker.rs,app.rs}`
- Modify: `core/pidroid-core/src/{lib.rs,broker/clock.rs}`
- Test: `core/pidroid-core/tests/app.rs` (`[[test]]` with `required-features = ["test-hooks"]`)

**Interfaces:**
- Consumes:
  - `Agent::{start, submit, resume, wake_state, close, approvals, grants, budget, export, secrets}`;
  - `store_provider_key`, `AgentConfig: Clone`, `close_timeout` (Task 2);
  - `Clock` (1a).
- Produces:

```rust
// waker.rs
pub const GRACE_MS: u64 = 120_000; pub const HEARTBEAT_MS: u64 = 60_000; pub const WAKELOCK_CAP_MS: u64 = 600_000;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct WakePlan { pub service: bool, pub wakelock_ms: Option<u64>, pub alarm_at_ms: Option<u64> }
impl WakePlan { pub const OFF: WakePlan; }
pub fn plan(wake: WakeState, now_ms: u64, paused: bool) -> WakePlan;
pub trait Platform: Send + Sync { fn apply(&self, plan: &WakePlan); }
#[cfg(feature = "test-hooks")] pub struct RecordingPlatform { pub plans: Mutex<Vec<WakePlan>> }  // impl Platform; new() -> Arc<Self>
// broker/clock.rs
pub struct OffsetClock; impl OffsetClock { pub fn new(offset_secs: i32) -> Self; pub fn set_offset_secs(&self, secs: i32); } // impl Clock: system time + stored offset
// app.rs
pub struct AppConfig { pub agent: AgentConfig, pub platform: Arc<dyn Platform>, pub tick: Duration /* 30 s */ }
#[derive(Debug, Clone, PartialEq, Eq)] pub enum AppStatus { Paused, Starting, Running, MissingKey, Failed(String) }
#[derive(Debug, thiserror::Error)] pub enum AppError { #[error("the agent is not running ({0:?})")] NotRunning(AppStatus), #[error(transparent)] Agent(#[from] AgentError), #[error(transparent)] Broker(#[from] BrokerError), #[error(transparent)] Policy(#[from] PolicyError), #[error(transparent)] Export(#[from] ExportError) }
pub struct App;
impl App {
    pub fn new(cfg: AppConfig) -> Arc<Self>;
    pub async fn start(self: &Arc<Self>, paused: bool) -> AppStatus;   // paused: apply OFF, do not boot; else boot (if a key is stored) and wake()
    pub fn alarm(self: &Arc<Self>);                                     // ignored while paused; else wake()
    pub async fn app_opened(self: &Arc<Self>) -> AppStatus;             // unpause, boot if needed, wake()
    pub fn status(&self) -> AppStatus;
    pub fn last_plan(&self) -> Option<WakePlan>;
    pub fn boot_ms(&self) -> Option<f64>;                              // last Agent::start duration
    pub async fn set_provider_key(self: &Arc<Self>, key: &str) -> Result<AppStatus, AppError>;
    pub async fn submit(&self, text: &str, request_id: &str) -> Result<SubmitOutcome, AppError>;
    pub fn pending_approvals(&self) -> Result<Vec<PendingApproval>, AppError>;
    pub async fn answer_approval(&self, id: &ApprovalId, answer: ApprovalAnswer) -> Result<(), AppError>;
    pub fn grant(&self, spec: GrantSpec) -> Result<i64, AppError>;
    pub fn revoke_prefix(&self, capability: &Capability, prefix: &str) -> Result<usize, AppError>;
    pub async fn export(&self, out: &Path, passphrase: &str) -> Result<ExportSummary, AppError>;
    pub async fn shutdown(&self, bound: Duration) -> Result<(), AppError>;  // close the agent within `bound`; then OFF and NotRunning
    #[cfg(feature = "test-hooks")] pub fn debug_resume_calls(&self) -> u32;
    #[cfg(feature = "test-hooks")] pub async fn with_agent<T>(&self, f: impl AsyncFnOnce(&Agent) -> T) -> Result<T, AppError>;
}
```

**The plan rules.** `at` is relative to `now`:

| Condition | `service` | `wakelock_ms` | `alarm_at_ms` |
|---|---|---|---|
| paused | false | None | None |
| active | true | `WAKELOCK_CAP_MS` | `now + HEARTBEAT_MS` |
| idle, `at - now <= GRACE_MS` | true | `WAKELOCK_CAP_MS` | `at` |
| idle, later `at` | false | None | `at` |
| idle, no `at` | false | None | None |

**How the app runs:**

- **Agent slot:** `tokio::sync::RwLock<Option<Agent>>`. Every agent method holds a read guard only for its call. No `ApprovalChannel`, `GrantAdmin` or `ModelBudget` leaves a method (the handles are tied to the agent's lifetime: 1a carry-over).
- **Waker task:** spawned once by `start`. It recomputes and applies the plan on every `wake_state` change, and every `tick` while `service`. It also applies `OFF` on pause, on `MissingKey`, on `Failed` and after `shutdown`.
- **Single-flight resume:** an `AtomicBool`. `Agent::resume` runs again at most 3 times in a row while it returns `RuntimeRestarted`.

- [ ] **Step 1: Write the failing tests** (`app.rs`, with `RecordingPlatform` and `tests/common`):
  - `plan_rules`: the table above, row by row, at `now = 1_000_000`. Check the boundaries `at = now + 120_000` (service on) and `now + 120_001` (off).
  - `start_without_key_disarms` (Review Focus 2): `config_without_key` gives `MissingKey`. The last plan is `OFF`, and `debug_resume_calls()` is 0.
  - `paused_start_does_not_boot`: `start(true)` gives `Paused` and plan `OFF`. `DataDir::open(root)` succeeds, which proves no agent holds it. Then `app_opened()` gives `Running`.
  - `turn_drives_plan`: a mock with a 1.5 s `Sleep` before the first chunk. During the turn a plan has `service: true` and `alarm_at_ms` within `[now+59 s, now+61 s]`. After it is answered, the last plan is `OFF`.
  - `tick_reapplies_while_active`: with `tick` 200 ms and a 1.5 s stall, at least 4 plans are applied during the turn.
  - `wake_is_single_flight` (Review Focus 1): park a turn with the approval fixture, call `alarm()` twice and `app_opened()` once within 10 ms. `debug_resume_calls()` is 1 once they settle.
  - `set_key_starts_agent`: `MissingKey`, then `set_provider_key("test-key")`, gives `Running`. A second call with the agent running replaces the secret through `Agent::secrets()`, and the next turn's request carries the new key (mock-recorded header).
  - `shutdown_bounded`: with `debugHangClose` and a 1 s bound, `shutdown` returns `Err(AppError::Agent(CloseTimeout))` within 6 s. `pending_approvals()` is then `NotRunning`, the last plan is `OFF`, and `DataDir::open(root)` succeeds.
  - `offset_clock_moves_local_day` (Review Focus 4): an `OffsetClock` at UTC 23:30 with offset 0 gives day D. After `set_offset_secs(3600)`, `local_day` gives D+1.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test app`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `revoke_prefix` lists grants (`GrantAdmin::list`), revokes those with `capability` and `Target::FsPrefix(p)` where `p == prefix`, and returns the count.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: per-process App with the wake plan, single-flight resume and a platform offset clock"`.

### Task 4: `/shared` mount over a `SharedFs` provider

**Files:**
- Create: `core/pidroid-core/src/vfs/shared.rs`
- Modify:
  - `core/schema/capabilities.schema.json` (`Mount` enum gains `/shared`), regenerated `runtime-js/src/generated/capabilities.d.ts`;
  - `broker/capability.rs` (`Mount::Shared`, defaults ask/ask);
  - `vfs/{mod.rs,ops.rs,readers.rs,list.rs,watch.rs}` (routing, `not_supported`);
  - `agent.rs` (`AgentConfig::shared`, passed to `Vfs`).
- Test: `core/pidroid-core/tests/vfs.rs`, `tests/capabilities.rs`

**Interfaces:**
- Consumes: `Vfs`, `FsError`, `Broker::authorize`, path `normalize` (1a).
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum SharedKind { File, Dir }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct SharedStat { pub kind: SharedKind, pub size: u64, pub mtime_ms: u64 }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct SharedEntry { pub name: String, pub stat: SharedStat }
pub trait SharedFs: Send + Sync {             // `rel`: the path's segments below the tree, already validated
    fn trees(&self) -> Vec<String>;
    fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError>;
    fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError>;
    fn read(&self, tree: &str, rel: &[&str], max: u64) -> Result<Vec<u8>, FsError>;   // over max: invalid LimitExceeded
    fn write(&self, tree: &str, rel: &[&str], bytes: &[u8]) -> Result<(), FsError>;  // create or replace; parent must exist
    fn mkdir(&self, tree: &str, rel: &[&str]) -> Result<(), FsError>;
    fn remove(&self, tree: &str, rel: &[&str], recursive: bool) -> Result<(), FsError>;
}
impl FsError { pub fn not_found(m) -> Self; pub fn not_supported(m) -> Self; pub fn invalid(m) -> Self; } // made pub for the JNI provider
#[cfg(feature = "test-hooks")] pub struct DirSharedFs;  // new(); add_tree(name, dir); debug_duplicate(tree, rel_dir, name) makes list/lookup see `name` twice
pub struct AgentConfig { /* + */ pub shared: Option<Arc<dyn SharedFs>> }
```

- [ ] **Step 1: Write the failing tests** (`vfs.rs`, with an agent whose `shared` is a `DirSharedFs` with tree `docs`):
  - `shared_lists_trees`: `vfs_list` of `/shared` gives `docs` as a directory. `vfs_list` of `/` includes `shared` only when `shared` is `Some`.
  - `shared_read_needs_grant_or_prefix`:
    - `vfs_open_reader` of `/shared/docs/a.txt` with no grant gives `permission_denied` `CapabilityRequired`.
    - After `GrantAdmin::set` (allow, `Always`, `FsPrefix("/shared/docs")`, `fs:/shared:read`), the read returns the file's bytes.
    - `/shared/other/x` is still refused.
  - `shared_write_mkdir_remove`: under a write lease on `t1`, `vfs_write` creates `/shared/docs/d/b.txt` after `vfs_mkdir` of `/shared/docs/d`. `vfs_remove` with `recursive` deletes `d`. A write without `call` asks (`CapabilityRequired`).
  - `shared_unsupported_ops`: rename, truncate, `list_files`, watch and append on `/shared/docs/…` give `not_supported`.
  - `shared_escape_refused`: `/shared/docs/../../files/x` normalizes to `/files/x`, which is outside the tree and checked as `/files`. `/shared/docs/%2e%2e` is a literal name.
  - `shared_ambiguous_and_missing` (Review Focus 5): with `debug_duplicate("docs", "", "dup.txt")`, reading `/shared/docs/dup.txt` gives `invalid` with the message containing `ambiguous`. A file deleted on disk after listing gives `not_found`.
  - `capabilities.rs`: `fs:/shared:read` and `fs:/shared:write` parse, and both default to `Ask`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run gen:types && cd ../core && cargo test -p pidroid-core --features test-hooks --test vfs --test capabilities`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `Resolved` gains a shared variant, used instead of `disk` for `/shared/...`.
  - The reader table gets an in-memory reader kind filled by `SharedFs::read(.., 32 MiB)`.
  - Without a provider, `/shared` does not exist (`not_found`).
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS, including env conformance, which is unaffected.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: /shared mount over a SharedFs provider"`.

### Task 5: Precompiled bytecode for the agent bundle

**Files:**
- Modify:
  - `core/pidroid-core/build.rs`;
  - `core/pidroid-core/Cargo.toml` (`rquickjs` as a build-dependency, `workspace = true`);
  - `runtime/{mod.rs,actor.rs,quickjs.rs}` (load from bytecode);
  - `agent.rs` (boot from `BUNDLE_BYTECODE`).
- Test: `core/pidroid-core/tests/turn.rs`, `tests/agent_lifecycle.rs`

**Interfaces:**
- Consumes: `AgentRuntime::load_module`, `Trust::Bundled` (1a).
- Produces:

```rust
pub const BUNDLE_BYTECODE: &[u8] = include_bytes!(env!("PIDROID_AGENT_BYTECODE"));      // agent.rs
#[cfg(feature = "test-hooks")] pub const BUNDLE: &str;  // the source stays embedded only for test-hooks builds
// AgentRuntime gains:
async fn load_bytecode(&self, name: &str, bytecode: &'static [u8], trust: Trust) -> Result<(), RuntimeError>;
pub struct AgentConfig { /* + */ #[cfg(feature = "test-hooks")] pub debug_boot_from_source: bool }
```

- **How `build.rs` compiles it:** a host `rquickjs::Runtime` and `Context`, then `Module::declare(ctx, "agent", source)?.write(WriteOptions { endianness: Little, ..Default::default() })`, written to `OUT_DIR/agent.qbc`. The build target's QuickJS reads it with `unsafe Module::load(ctx, bytes)`. It is the same rquickjs-sys version and the same C source, and every target ABI is little-endian. Debug info is kept, so stack traces stay readable.
- **No silent fallback.** A bytecode load failure is a boot error. The Android self-test `turn_against_mock` (Task 7) proves the target reads host-written bytecode.

- [ ] **Step 1: Write the failing tests:**
  - `turn.rs`: `boot_from_source_and_bytecode_agree`. The same mocked turn under `debug_boot_from_source` false and true gives identical transcripts.
  - `agent_lifecycle.rs`: `bytecode_is_smaller_to_boot`, an `#[ignore]` measurement. It prints the median of 5 `Agent::start` times for each mode and asserts only that both boot. Task 11 records its output.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test turn boot_from_source`. Expected: FAIL (no field).
- [ ] **Step 3: Implement it.** `QuickJsRuntime::load_bytecode` mirrors `load_module`: same slice handling, then `Module::load(...)?.eval()`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS. Every agent test now boots from bytecode, and the no-test-hooks build embeds no source.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: boot the agent bundle from build-time QuickJS bytecode"`.

### Task 6: Android app module, two build profiles, `Application` and JNI init with the Keystore

**Files:**
- Move: `git mv android/spike-app/{settings.gradle.kts,build.gradle.kts,gradle.properties,gradlew,gradlew.bat,gradle,app} android/`. Delete `android/spike-app/README.md` and the spike's `MainActivity.kt`/`Native.kt`. Update `.gitignore` paths (`android/.gradle`, `android/app/build`, …).
- Create:
  - `scripts/build-android-libs.sh`, `android/README.md`, `android/app/src/main/res/xml/data_extraction_rules.xml`;
  - `android/app/src/main/java/app/pidroid/{PidroidApp,MainActivity}.kt`;
  - `android/app/src/main/java/app/pidroid/core/{Native,HostBridge,Core,KeystoreWrapper}.kt`;
  - `android/app/src/{debug,release}/java/app/pidroid/DebugHooks.kt`;
  - `core/pidroid-core/src/jni/{mod.rs,bridge.rs}` (replacing `jni.rs`; spike entry points deleted).
- Modify:
  - `android/app/build.gradle.kts`, `android/settings.gradle.kts` (`rootProject.name = "pidroid"`), `AndroidManifest.xml`;
  - `scripts/test.sh` (Gradle step when `ANDROID_HOME` is set: `./gradlew :app:testDebugUnitTest :app:assembleDebug :app:assembleRelease`).

**Interfaces:**
- Consumes: `App`, `AppConfig`, `AppStatus`, `OffsetClock` (Task 3); `KeyWrapper`, `FileKeyCipher` (Task 1); `SharedFs` (Task 4).
- Produces (Kotlin):

```kotlin
object Native {                       // app.pidroid.core; JNI symbols Java_app_pidroid_core_Native_*
  external fun init(configJson: String, bridge: HostBridge): String  // {"dataDir","utcOffsetSecs","paused","mockOrigin"?} -> status JSON
  external fun status(): String       // {"status":"paused|starting|running|missing_key|failed","error"?,"wake":{"active","atMs"},"plan":{"service","wakelockMs","alarmAtMs"}|null,"bootMs","clockOffsetSecs"}
  external fun alarm(utcOffsetSecs: Int)
  external fun appOpened(): String
  external fun setUtcOffset(secs: Int)
  external fun setProviderKey(key: String): String
  external fun submit(text: String, requestId: String): String   // blocks; {"outcome":"answered|parked"} or {"error"}
  external fun exportTo(path: String, passphrase: String): String
  external fun shutdown(boundMs: Long): String
  external fun inspectArchive(archive: String, passphrase: String): String   // Task 10
  external fun restore(dataDir: String, archive: String, passphrase: String): String   // Task 10
}
class HostBridge(context: Context) {  // called from Rust; every method catches Throwable and reports it as an error result
  fun wrapKey(plain: ByteArray): ByteArray; fun unwrapKey(wrapped: ByteArray): ByteArray   // KeystoreWrapper
  fun applyWake(service: Boolean, wakelockMs: Long, alarmAtMs: Long)                       // -1 = none; Task 8 implements
  fun safTrees(): String; fun safCall(op: String, tree: String, relJson: String, data: ByteArray?): SafResult  // Task 9
}
object Core { fun init(app: Application); val ready: Boolean }   // the once-per-process entry
```

- **Rust (`jni/bridge.rs`):** `AndroidBridge { vm: JavaVM, bridge: Global<JObject> }` implements `KeyWrapper` (kind 1), `Platform` and `SharedFs`.
  - Every upcall runs inside `vm.attach_current_thread(|env| …)`. A pending Java exception is cleared and turned into an error before returning.
  - `SharedFs` is a stub returning `not_supported` until Task 9.
- **The singleton (`jni/mod.rs`):** one `OnceLock<Core { rt: tokio Runtime, app: Arc<App>, clock: Arc<OffsetClock> }>`. A second `init` returns the current status.
  - `init` builds the cipher on the calling thread with `FileKeyCipher::open_or_create(keys, &bridge)`, then spawns `app.start(paused)` and returns at once. A cipher failure gives `{"status":"failed","error":…}` and installs nothing.
- **`PidroidApp.onCreate`:**
  1. `Os.setenv("TMPDIR", cacheDir.absolutePath, true)` before anything loads the library (1a carry-over).
  2. In the `:restore` process (`Application.getProcessName()` ends with `:restore`), stop there.
  3. Otherwise call `Core.init(this)`. It runs `DebugHooks.beforeInit()` (debug: may start `MockServer` and return its origin), then `Native.init` on the main thread. Init is cheap: one Keystore unwrap, with the boot asynchronous.
  - `paused` comes from `UserStop` (Task 8; `false` until then).
- **`MainActivity`:** framework views only.
  - `onResume` calls `Native.appOpened()`.
  - It shows `status()`, has a password `EditText` with a "Save key" button (`setProviderKey`), and a "Send test turn" button that runs `submit("hello", uuid)` on a background thread.
  - This is the owner's real-key path on the device build. Keys never go through intent extras or logs.
- **Gradle:**
  - Tasks `buildRustDebug` and `buildRustRelease` run `scripts/build-android-libs.sh <outDir> [test-hooks]` into `app/build/rustJniLibs/<type>`. They are registered with `variant.sources.jniLibs?.addGeneratedSourceDirectory`.
  - The script `cd`s to `core/`, runs `npm ci` only if `runtime-js/node_modules` is missing, then `npm run build` and `npm run build:conformance`. It then runs `cargo ndk -t arm64-v8a -t x86_64 -o <out> build --release -p pidroid-core [--features test-hooks]` with the bindgen variables from `scripts/test.sh`.
  - The copied assets (`conformance.mjs`, `anthropic_hello.sse`) become debug-only.
  - `checkJniLibs` and the committed `src/main/jniLibs/` are removed.

- [ ] **Step 1: Write the failing check.** Add to `scripts/test.sh` the Gradle step plus `unzip -l app/build/outputs/apk/release/app-release.apk | grep -q lib/x86_64/libpidroid_core.so`. Run `ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370 bash scripts/test.sh`. Expected: FAIL (no `android/app` yet).
- [ ] **Step 2: Implement the move, Gradle, the script, the manifest and the Kotlin and Rust above.**
- [ ] **Step 3: Verify the build.** Run the same command. Expected: PASS. Both APKs build, and `nm -D --defined-only` on the release `x86_64` library shows no `Java_app_pidroid_debug_` symbol.
- [ ] **Step 4: Verify on the emulator.**
  - Push the release APK with `npx runcloud asset push --name pidroid-dev --json app-release.apk`, then `runcloud android create --install-asset <id> --rm`, `launch-app <id> app.pidroid.dev` and `logs <id> --tail 200`.
  - Expected: `Pidroid: core init status=missing_key` and no crash. A second launch keeps the same `keys/secret.key`; the log prints its kind byte, `1`.
- [ ] **Step 5: Commit.** Run `git add android scripts .gitignore core && git commit -m "feat: production Android app module with the Keystore-wrapped key and two build profiles"`.

### Task 7: Self-test harness on the emulator (keystore, SQLite build, conformance, mock turn)

**Files:**
- Create:
  - `core/pidroid-core/src/conformance.rs` (`#[cfg(feature = "test-hooks")]`), `core/pidroid-core/src/jni/debug.rs`;
  - `android/app/src/debug/java/app/pidroid/debug/{DebugNative,SelfTest,SelfTestActivity}.kt`, `android/app/src/debug/AndroidManifest.xml` (deep-link activity);
  - `scripts/emulator-selftest.sh`.
- Modify: `core/pidroid-core/tests/{env_conformance.rs,storage_conformance.rs}` (use `conformance.rs`), `MockServer.kt` (moved to the debug set; fixed port 18080).

**Interfaces:**
- Consumes: `App::with_agent` (Task 3), `Agent::debug_load_module/debug_call` (1a), the `Native` init path (Task 6).
- Produces:

```rust
// conformance.rs (test-hooks)
pub const EXEC_CASES: [&str; 6]; pub const SYMLINK_CASES: [&str; 3];        // moved from tests/env_conformance.rs
pub async fn run_env_conformance(agent: &Agent, source: &str) -> Result<Value, String>;
pub fn check_env_result(v: &Value) -> Result<String /* summary */, String>; // the exact-set assertions of env_conformance.rs, as errors
pub async fn run_storage_conformance(dir: &Path, source: String) -> Result<Value, String>; // DataDir::open + PolicyStore::in_data_dir: locked (1a carry-over)
pub fn sqlite_compile_options() -> Vec<String>;                              // PRAGMA compile_options on an in-memory connection
```

```kotlin
object DebugNative { external fun debugCall(op: String, json: String): String }  // Java_app_pidroid_debug_DebugNative_debugCall
object SelfTest { fun run(context: Context, suite: String); fun resumePending(context: Context) }
```

- **`debugCall` ops** (JSON in, JSON out):
  - `keystoreProbe {dir, alias?}`: a fresh `FileKeyCipher` in `dir` with an optional other alias. It seals, reopens with a new instance, opens, and returns the kind byte.
  - `sqliteOptions`;
  - `storageConformance {dir, source}`;
  - `envConformance {source}`: a fresh test-hooks `Agent` in `cacheDir/selftest/env` with the mock origin, checked by `check_env_result`;
  - `turn {text}`: `App::submit` plus the transcript;
  - `status`;
  - `bootTimes {n, source}` (Task 11);
  - `vfs {fn, args, call?}`: `debug_host_call` through `with_agent` (Task 9).
  - `tmpdir`: `std::env::temp_dir()` (Task 10).
- **Self-tests** in this task (suite `core`):
  - `keystore_roundtrip`: the kind is `1`, and the sealed value opens after reopening.
  - `keystore_alias_missing` (Review Focus 3): probe a scratch dir, then delete that alias with `KeyStore.deleteEntry` and probe again. It must give an error that names `secret.key`, and the key file bytes are unchanged.
  - `sqlite_no_load_extension`: the options contain `OMIT_LOAD_EXTENSION` and no `ENABLE_LOAD_EXTENSION`.
  - `storage_conformance`: 33 passed, 0 failed.
  - `env_conformance`: `check_env_result` is Ok; this is env conformance on Android (1a R-d).
  - `turn_against_mock`: `setProviderKey("test-key")`, then a turn answered `Hello there.` from bytecode.

- [ ] **Step 1: Write the failing tests.**
  - Linux: `env_conformance.rs` and `storage_conformance.rs` call `pidroid_core::conformance::*`, with `storage_policy_db_is_locked` added. While the conformance run holds its dir, `DataDir::open(dir)` gives `Locked`.
  - Device: the six self-tests above.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test env_conformance --test storage_conformance`. Expected: FAIL (no module).
- [ ] **Step 3: Implement it.**
  - **`emulator-selftest.sh <suite>`:**
    1. Build `assembleDebug`.
    2. Push it with `runcloud asset push --json`.
    3. `runcloud android create --install-asset <id> --hard-timeout 30m --json`, then `launch-app <id> app.pidroid.debug`.
    4. `open-url --id <id> pidroid-debug://selftest/<suite>`.
    5. `logs <id> -f --json` until `SELFTEST DONE`, printing `PidroidTest` lines.
    6. `delete <id>`. Exit non-zero on any `FAIL` or after 25 min.
  - **`SelfTestActivity`** handles the deep link and runs the suite on a background thread.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`, then `scripts/emulator-selftest.sh core`. Expected: PASS, and `SELFTEST DONE passed=6 failed=0`.
- [ ] **Step 5: Commit.** Run `git add core android scripts && git commit -m "test: in-app self-tests on the emulator; conformance runners shared with Linux; lock the storage conformance dir"`.

### Task 8: Foreground service, alarms, wakelock, boot, time zone and user Stop

**Files:**
- Create:
  - `android/app/src/main/java/app/pidroid/lifecycle/{AgentService,Waker,PlatformReceiver,UserStop}.kt`;
  - `android/app/src/test/java/app/pidroid/lifecycle/{UserStopTest,OffsetsTest}.kt`.
- Modify: `HostBridge.kt` (`applyWake`), `Core.kt` (`paused`, offset), `AndroidManifest.xml` (service, receiver), `jni/mod.rs` (`alarm`, `setUtcOffset`), `SelfTest.kt` (suite `lifecycle`).

**Interfaces:**
- Consumes: `WakePlan` via `HostBridge.applyWake`; `Native.{alarm, appOpened, setUtcOffset, status}` (Task 6); `MockServer` stall mode.
- Produces:

```kotlin
object Waker { fun apply(ctx: Context, service: Boolean, wakelockMs: Long, alarmAtMs: Long); fun rearmFromPrefs(ctx: Context); fun armedAtMs(ctx: Context): Long? }
class AgentService : Service() { companion object { fun start(ctx: Context); fun stop(ctx: Context); @Volatile var running: Boolean } }
class PlatformReceiver : BroadcastReceiver()  // ACTION_ALARM (app.pidroid.ALARM), BOOT_COMPLETED, TIMEZONE_CHANGED
data class ExitRecord(val reason: Int, val timestampMs: Long)
object UserStop { fun decide(records: List<ExitRecord>, lastSeenMs: Long, pausedNow: Boolean): Pair<Boolean /*paused*/, Long /*lastSeen*/>; fun checkAtStart(ctx: Context): Boolean; fun clear(ctx: Context) }
object Offsets { fun secondsFor(zoneId: String?, nowMs: Long): Int }  // null id -> TimeZone.getDefault()
```

- **`Waker.apply`:**
  - `service` starts or stops `AgentService`. The service calls `startForeground(id, notification, FOREGROUND_SERVICE_TYPE_SPECIAL_USE)` on the low-importance channel `agent`.
  - `wakelockMs >= 0` calls `acquire(wakelockMs)`; otherwise the lock is released. Both write a `wakelock` report (a Rust-side `PolicyStore::add_report` in `bridge.rs`, `{held, capMs}`).
  - `alarmAtMs >= 0` calls `setExactAndAllowWhileIdle`, otherwise `cancel`. The value is stored in SharedPreferences `waker` (`alarmAtMs`), so boot can re-arm it.
- **`PlatformReceiver`:**
  - **Alarm:** unless `UserStop` says paused, it first starts `AgentService` (inside the alarm's background-start window), then calls `Native.alarm(Offsets.secondsFor(null, now))`. The Rust plan stops the service if no work is due (ruling 1b-R4).
  - **`BOOT_COMPLETED`:** `Waker.rearmFromPrefs` only (spec §7.1). It never inits the core beyond what `Application` does, and never starts the service.
  - **`TIMEZONE_CHANGED`:** `Native.setUtcOffset(Offsets.secondsFor(intent.getStringExtra(Intent.EXTRA_TIMEZONE), now))`.
- **User Stop:** `UserStop.checkAtStart` reads `ActivityManager.getHistoricalProcessExitReasons(packageName, 0, 5)`. `decide` returns paused when the newest record newer than `lastSeenMs` has `REASON_USER_REQUESTED`. Paused stays stored (prefs `userstop`) until `MainActivity.onResume` calls `UserStop.clear` before `Native.appOpened`.

- [ ] **Step 1: Write the failing tests.**
  - **JVM:**
    - `UserStopTest`: these decide cases:
      - newest `USER_REQUESTED` newer than lastSeen → paused;
      - the same record already seen → keeps `pausedNow`;
      - newest `SIGNALED` after an older `USER_REQUESTED` → keeps `pausedNow`;
      - empty → keeps it.
    - `OffsetsTest`: `Asia/Kolkata` → 19800; `America/New_York` at 2026-07-01 → -14400 and at 2026-12-01 → -18000; an unknown id → 0.
  - **Self-tests** (suite `lifecycle`):
    - `active_turn_arms_heartbeat`: during a stalled mock turn (`pidroid-stall-once`), `AgentService.running`, the wakelock is held and `Waker.armedAtMs` is within 59–61 s of now.
    - `idle_stops_service`: after an answered turn, within 5 s `running` is false and no alarm is armed (`PendingIntent` `FLAG_NO_CREATE` is null).
    - `timezone_offset_applied`: deliver a `TIMEZONE_CHANGED` intent with `Asia/Kolkata` to `PlatformReceiver.onReceive`. `status().clockOffsetSecs` is 19800.
    - `boot_rearms_alarm`: store `alarmAtMs = now + 10 min`, cancel the alarm, call the receiver with `BOOT_COMPLETED`. The `PendingIntent` exists.
    - `kill_resume_via_alarm`: write `pending.json`, start a stalled turn, wait 3 s, then `Process.killProcess(myPid())`. On the next start (the heartbeat alarm, within 90 s), `SelfTest.resumePending` waits for `status` `running` and an idle wake. It asserts the transcript is `[stall marker, "Hello there."]` and logs the restart-to-answered time.
    - `exit_reason_logged`: logs the newest exit record (reason and description). This is informational: the script runs it after `terminate-app` so the run records what run.cloud's stop maps to on API 36.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd android && ./gradlew :app:testDebugUnitTest`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `./gradlew :app:testDebugUnitTest`, then `scripts/emulator-selftest.sh lifecycle`. Expected: PASS, with `kill_resume_via_alarm` reporting a recovery time under 90 s (spec §4 target, outside Doze). The Doze-forced run and the Task-Manager Stop run need adb and are the owner's Pixel tests (README checklist).
- [ ] **Step 5: Commit.** Run `git add android core && git commit -m "feat: specialUse foreground service, exact-alarm heartbeat, wakelock, boot re-arm, time zone and user-Stop check"`.

### Task 9: SAF adapter for `/shared`

**Files:**
- Create:
  - `android/app/src/main/java/app/pidroid/shared/{SafTrees,SafFs}.kt`;
  - `android/app/src/debug/java/app/pidroid/debug/TestDocumentsProvider.kt` (+ debug manifest `<provider>` with `android.content.action.DOCUMENTS_PROVIDER`, authority `${applicationId}.testdocs`).
- Modify:
  - `HostBridge.kt` (`safTrees`, `safCall`), `jni/bridge.rs` (`SharedFs` over the upcalls), `jni/mod.rs` (`addSharedTree`, `forgetSharedTree`);
  - `MainActivity.kt` ("Pick folder" with `ACTION_OPEN_DOCUMENT_TREE`; list and forget trees), `SelfTest.kt` (suite `saf`).

**Interfaces:**
- Consumes: `SharedFs` (Task 4), `App::grant`/`revoke_prefix` (Task 3).
- Produces:

```kotlin
object SafTrees { fun add(ctx: Context, treeUri: Uri): String /* name */; fun forget(ctx: Context, name: String); fun all(ctx: Context): Map<String, Uri> }
class SafResult(@JvmField val json: String, @JvmField val bytes: ByteArray?)  // json {"ok":true,"value":…} | {"ok":false,"code":"<FileErrorCode>","message":…}
object SafFs { fun call(ctx: Context, op: String, tree: String, rel: List<String>, data: ByteArray?): SafResult }  // op: stat|list|read|write|mkdir|remove
```

```kotlin
// Native additions
external fun addSharedTree(name: String): String     // mints the always read grant on FsPrefix("/shared/<name>")
external fun forgetSharedTree(name: String): String  // revoke_prefix
```

- **`SafTrees`:**
  - `add` calls `takePersistableUriPermission(READ|WRITE)`.
  - The name comes from the tree's display name: characters outside `[A-Za-z0-9._ -]` become `_`, it is trimmed, and `-2`, `-3`, … is appended when taken.
  - The map is stored in prefs `saf`.
  - `forget` releases the permission.
- **`SafFs`** walks from the tree root through `DocumentsContract.buildChildDocumentsUriUsingTree` queries, matching display names byte-exact. More than one match gives `invalid` `ambiguous name: <name>`.
  - It reads with `openInputStream`, refusing more than the `max` Rust passes (`LimitExceeded`).
  - It writes with `openOutputStream(uri, "wt")`, after `createDocument` when the file is missing.
  - `mkdir` uses `MIME_TYPE_DIR`; `remove` uses `deleteDocument`, which is recursive for providers.
  - A missing document is `not_found`.
- **`TestDocumentsProvider`** is a debug-only provider over `filesDir/testdocs`. It implements `queryRoots`, `queryDocument`, `queryChildDocuments`, `openDocument`, `createDocument`, `deleteDocument` and `isChildDocument`. It has a test hook that lists one child twice. The app reaches its own tree URIs without a grant (same uid).

- [ ] **Step 1: Write the failing self-tests** (suite `saf`). Each adds the test provider's tree as `testdocs` through `SafTrees.add` and `addSharedTree`.
  - `saf_roundtrip`:
    - Under a write lease, `vfs_mkdir /shared/testdocs/d`, then `vfs_write /shared/testdocs/d/a.txt` ("hi").
    - Reading it back gives "hi". `vfs_list` of `d` gives `a.txt`, file, size 2. Recursive `vfs_remove` of `d` makes it `not_found`.
  - `saf_read_grant_from_pick`: after `addSharedTree`, a read without a lease succeeds. After `forgetSharedTree`, it is `CapabilityRequired`.
  - `saf_duplicate_names` (Review Focus 5): with the hook on, reading the duplicate gives `invalid` `ambiguous`.
  - `saf_missing_document`: a file deleted directly in `filesDir/testdocs` gives `not_found`.
- [ ] **Step 2: Run them and confirm they fail.** Run `scripts/emulator-selftest.sh saf`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/emulator-selftest.sh saf` and `scripts/test.sh`. Expected: PASS. A real picker run against device storage is on the owner's Pixel checklist.
- [ ] **Step 5: Commit.** Run `git add android core && git commit -m "feat: SAF-backed /shared trees through the platform adapter"`.

### Task 10: Restore in its own process; inspect with TMPDIR

**Files:**
- Create: `android/app/src/main/java/app/pidroid/restore/RestoreActivity.kt`
- Modify:
  - `jni/mod.rs` (`inspectArchive`, `restore`, `exportTo`, `shutdown`);
  - `AndroidManifest.xml` (activity in `:restore`, not exported);
  - `MainActivity.kt` ("Export…" and "Restore…" with `ACTION_CREATE_DOCUMENT`/`ACTION_OPEN_DOCUMENT`; the archive is copied to `cacheDir/restore.age`);
  - `SelfTest.kt` (suite `restore`).

**Interfaces:**
- Consumes: `App::export`, `App::shutdown` (Task 3); `export::{inspect_archive, restore}` (1a Task 17); `RestoreConfirm::Confirmed`.
- Produces:

```kotlin
object Restore { fun begin(ctx: Context, archive: File) }  // Native.shutdown(15000); start RestoreActivity(archive); Process.killProcess(myPid())
```

- **The special state (O12).** Restore runs only in the `:restore` process, after the main process has shut down (bounded close, then exit). Its `Application` does not init the core: `restore` and `inspectArchive` are free functions that never touch the `App`. There are no other runtime guards.
  - An alarm that starts the main process meanwhile finds the data directory locked, so the app reports `Failed` (accepted, O12).
- **`RestoreActivity`** asks for the passphrase (a password field).
  - It calls `Native.inspectArchive` and shows the databases, file count and restored `always` grants as plain text. This is the 1c trusted card's data.
  - On "Replace all data" it calls `Native.restore(filesDir/pidroid, archive, pass)`, deletes the archive copy, relaunches `MainActivity` and exits.
  - The debug build accepts a `debugPassphrase` extra for the self-test.
- **TMPDIR** was set to `cacheDir` in both processes (Task 6), so `inspect_archive` stages under `cacheDir` and never under `/data/local/tmp`.

- [ ] **Step 1: Write the failing self-test** (suite `restore`, `export_inspect_restore`):
  1. Write `/files/marker.txt` = `"before"` (a `vfs` debug op under a lease), then `exportTo(cacheDir/x.age, "pw-selftest")`.
  2. Overwrite the marker with `"after"`.
  3. `inspectArchive` lists `db/harness.db` and `policy/policy.db`, and the debug op `tmpdir` equals `cacheDir`.
  4. Write `pending.json` and call `Restore.begin` with `debugPassphrase`.
  5. After the relaunch, `resumePending` asserts the marker reads `"before"` and status is `running`.
- [ ] **Step 2: Run it and confirm it fails.** Run `scripts/emulator-selftest.sh restore`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/emulator-selftest.sh restore`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add android core && git commit -m "feat: export, inspect and restore on Android; restore runs in its own process"`.

### Task 11: Boot measurements and records

**Files:**
- Create: `docs/perf/2026-11-26-phase1b-boot.md`
- Modify:
  - `jni/debug.rs` (`bootTimes`), `SelfTest.kt` (suite `perf`, not part of `all`);
  - `android/README.md` (the owner's Pixel checklist);
  - this plan's "Rulings" if numbers change a ruling.

**Interfaces:**
- Consumes: `debug_boot_from_source` (Task 5), `Agent::close` (Task 2), `App::boot_ms` (Task 3).
- Produces: `bootTimes {n, source} -> {"ms":[…],"median":…}`. Each boot uses a fresh dir under `cacheDir/boot-<i>` with the mock origin, `Agent::start`, and then `close()`; there is no drop race (1a carry-over).

- [ ] **Step 1: Measure on Linux.** Run `cd core && cargo test --release -p pidroid-core --features test-hooks --test agent_lifecycle bytecode_is_smaller_to_boot -- --ignored --nocapture`. Expected: two medians printed.
- [ ] **Step 2: Measure on the emulator.** Run `scripts/emulator-selftest.sh perf` (5 boots per mode, plus the `kill_resume_via_alarm` recovery time from Task 8's run). Expected: `PASS boot_source`/`boot_bytecode`, with medians logged.
- [ ] **Step 3: Record.** Write `docs/perf/2026-11-26-phase1b-boot.md`:
  - a table of mode × host (Linux release, emulator API 36 x86_64) × median/max;
  - the spike's 521 ms emulator median for comparison;
  - the 300 ms guideline (OD-18; the owner decides);
  - the APK and library sizes;
  - "Pixel: pending owner run".

  Add the owner checklist to `android/README.md`:
  - real-key turn on the device build;
  - `dumpsys deviceidle force-idle` recovery;
  - Task Manager Stop then an alarm: stays paused until opened;
  - picker on real storage;
  - StrongBox present;
  - boot medians.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add docs android core && git commit -m "docs: phase 1b boot measurements (source vs bytecode) and the device checklist"`.

### Task 12: Remove response-side secret scrubbing in egress

Owner-confirmed (2026-11-26). These go:

- redaction of the response URL, response header values and error messages;
- the response header-name check (`name_has_secret`, which drops headers);
- the remembered-values `redact` list in `SecretSet`.

These stay:

- the request-side placeholder rule;
- origin binding;
- stripping substituted headers on redirect hops.

**Files:**
- Modify: `core/pidroid-core/src/egress/mod.rs` (`SecretSet.redact`, `EgressSecrets::set`, `redact`, `name_has_secret`, their call sites, the `REDACTED` constant, the module doc)
- Test: `core/pidroid-core/tests/egress.rs` (`header_names_redacted`, `header_names_redacted_mixed_case_secret` and every other assertion on `[redacted]`; find them with `grep -rn 'redact' core/pidroid-core/tests`), `tests/adversarial_secrets.rs`

**Interfaces:**
- Consumes: `EgressSecrets`, `check_and_substitute` (1a).
- Produces: no new API. `SecretSet { bindings }` only.

- [ ] **Step 1: Write the failing tests.**
  - Replace the redaction tests with `response_passes_through_unscrubbed`: a granted mock echoes the request's `x-api-key` value in a response header and in the `Location` of a 302 to itself. `fetch` returns the header value as sent.
  - Keep (and if missing add) `placeholder_in_body_refused`, `placeholder_wrong_origin_refused` and `redirect_strips_substituted_header` (cross-origin hop gets no key). They prove the request side is unchanged.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test egress --test adversarial_secrets`. Expected: FAIL (the value comes back `[redacted]`).
- [ ] **Step 3: Implement it.**
  - Delete the code above.
  - Rewrite the module doc's opening and its residual-risk note: "Secret values are never written into a response by egress, but responses are passed to JS as received: an origin a secret is bound to that reflects the key (in a body, header, redirect URL or error text) hands it to JS. Bind secrets only to origins trusted not to reflect them (owner decision 2026-11-26)."
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "refactor: drop response-side secret scrubbing in egress (owner decision)"`.

---

## Rulings and spec interpretations

These are rulings made while writing this plan. Each says what it costs if wrong.

- **1b-R1 (K1 AAD).** K1 asked for AAD = name ‖ canonical binding JSON. Since R3, the binding is inside the sealed plaintext, so AES-GCM already authenticates it with the value. The AAD stays the name. *Cost: none.*
- **1b-R2 (K1 "format byte").** Both the key file and each sealed entry carry a version byte. The secrets file goes to format 2, and older data is refused (O11). *Cost: dev data dirs must be deleted once.*
- **1b-R3 (envelope key).** The Keystore wraps a 32-byte data key. Rust seals with it in-process, after one unwrap per process. Spec §6.1 calls this the "secret wrapping key". *Cost: the data key sits in process memory (zeroized when dropped), which is the same exposure as the secret values egress already holds.*
- **1b-R4 (alarm starts the service first).** The alarm receiver starts `AgentService` before calling Rust, so the start happens inside the alarm's background-start window. Rust stops it if nothing is due. Spec §6.4 says "starts the foreground service if work is due". *Cost: a brief service start on a stale alarm.*
- **1b-R5 (boot re-arm).** The next alarm time is kept in Kotlin SharedPreferences, and `BOOT_COMPLETED` re-arms it without Rust. *Cost: none.*
- **1b-R6 (UTC offset, not zone rules).** Kotlin passes the offset at init, on `TIMEZONE_CHANGED` and on every alarm. A DST change is picked up within one heartbeat or alarm. *Cost: a budget day can roll up to one wake late around a DST change.*
- **1b-R7 (user Stop is sticky).** A user-requested exit pauses the app until an Activity opens. While paused, the agent is not even booted, because a booted harness would resume through its own wake timer. *Cost: Inbox and Home data are unavailable to background code while paused, as intended.*
- **1b-R8 (in-process timer).** The adapter's wake timer (a JS `setTimeout` on Rust-backed timers, 1a) is the in-process timer for short sleeps. No second Rust timer is added. *Cost: none.*
- **1b-R9 (JNI providers in 1b).** Only what 1b's own code and tests need: the lifecycle upcalls, the Keystore and SAF, behind Rust traits (`Platform`, `KeyWrapper`, `SharedFs`). The generic `device_call(provider, op, json)` with notifications and actions, share-in, intents-out and share-out arrives with `pidroid:device` and the device built-in in **1d**. Unlock-required approval notifications arrive with the trusted card in **1c**. The FGS notification is lifecycle, not a provider. *Cost: none.*
- **1b-R10 (`/shared` defaults).** `fs:/shared:read` and `fs:/shared:write` default to ask. Picking a tree mints an always read grant on its prefix. Writes ask. Trees are a Kotlin-owned registry, so `policy.db` has no new table. *Cost: a write to a picked folder needs a card or a lasting grant.*
- **1b-R11 (restore process).** Restore runs in a separate `:restore` process after a bounded `Agent::close` and exit of the main process (O12: special state, no runtime guards). 1c's Flutter restore UI must launch this activity, not run restore in the main process. *Cost: one plain-View screen outside Flutter.*
- **1b-R12 (device tests).** There is no adb on run.cloud, so device tests are in-app self-tests triggered by a deep link, and JVM unit tests cover the pure Kotlin logic. The owner's Pixel runs cover what needs adb or real hardware: Doze, the Task-Manager Stop, StrongBox, real storage and a real key. *Cost: these stay unverified until the owner's run.*
- **1b-R13 (spike app).** It is evolved into `android/` and its spike entry points are deleted. The spike report keeps the results. *Cost: rerunning spike 0.1 means checking out an older commit.*
- **1b-R14 (no minify in 1b).** R8 and keep rules for JNI-called classes (Appendix A lesson) arrive with release signing in Phase 4. *Cost: a larger device APK for now.*
- **Owner decision (2026-11-26):** response-side secret scrubbing is removed (Task 12).

## Later plans

- **1c, Flutter shell** (unchanged from plan 1a), plus:
  - frb attaches to the existing `App` (Task 3) instead of making its own;
  - the restore UI launches `RestoreActivity` (1b-R11);
  - unlock-required notification approvals.
- **1d, built-ins** (unchanged from plan 1a), plus the generic `device_call` provider table with notifications with actions, share-in (`/inbox`), intents-out and share-out (FileProvider, never extras over 1 MB) (1b-R9).
- **A later phase (owner, 2026-11-26): support every valid filename, including RTL and ZWNJ (Cf).** Replace the blanket Cf refusal in fs paths and URLs, including `/shared` names, with escaped rendering on approval cards.
- **Phase 2 entry condition (1a):** Rust binds the tool-call id and task id before untrusted extension JS shares the runtime.
- **Phase 4:**
  - release signing; drop the `.dev` suffix so the app replaces the current PiDroid (OD-10);
  - R8 with JNI keep rules;
  - the Play-policy review of `USE_EXACT_ALARM` and `specialUse`.
