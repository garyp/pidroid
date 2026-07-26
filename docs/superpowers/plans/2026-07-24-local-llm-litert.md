# Local On-Device LLM (LiteRT-LM) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Run pi-coding-agent against a model executing fully on-device (Android, Pixel 10 Pro), with tool calling, via LiteRT-LM.

**Architecture:** Two self-contained Tauri mobile plugins — `tauri-plugin-file-downloader` (Android `DownloadManager` behind a model-agnostic API) and `tauri-plugin-local-llm` (LiteRT-LM Kotlin engine host) — plus a `pidroid-local` custom provider (`streamSimple`) registered in the agent worker, a static model catalog, and a Settings "Local model" section. Spec: `docs/superpowers/specs/2026-07-24-local-llm-litert-design.md`.

**Tech Stack:** Tauri 2 mobile plugins (Rust + Kotlin), `com.google.ai.edge.litertlm:litertlm-android` (Google Maven), Android `DownloadManager`, pi-coding-agent `registerProvider`/`streamSimple`, vitest / Playwright / Android emulator suite.

## Global Constraints

- TS strict mode, `verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters` (unused imports break the build).
- No mid-function dynamic `import()` without a justifying comment.
- Never import `@earendil-works/pi-ai/compat`.
- Plugin self-containment (spec §Decisions 2): plugins never import PiDroid code; Kotlin uses `applicationContext` only; PiDroid-specific logic (catalog, UI, provider, service-IPC coverage) stays in the app.
- Plugins live in `src-tauri/plugins/<name>/`; the shadow dir `src-tauri/android/` is NOT touched by plugin work (except where a task explicitly says so).
- Android verification is mandatory for worker/Rust changes: run the targeted `tests/android` spec(s) before reporting a task DONE (AGENTS.md rule).
- Emulator LLM tests use a tiny but REAL `.litertlm` model (Qwen3-0.6B), never a fake fixture.
- Commit after each green step batch; commit messages end with the standard Co-Authored-By/Claude-Session trailer used on this branch.

## File Structure (once complete)

```
src-tauri/
  Cargo.toml                          # gains [workspace] members = ["plugins/*"]
  capabilities/default.json           # gains file-downloader:default, local-llm:default
  src/lib.rs                          # registers both plugins
  plugins/
    tauri-plugin-file-downloader/
      Cargo.toml  build.rs
      permissions/default.toml
      src/{lib.rs,models.rs,desktop.rs,mobile.rs,sha256.rs}
      android/{build.gradle.kts, settings.gradle, src/main/AndroidManifest.xml,
               src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt}
      guest-js/index.ts
      README.md
    tauri-plugin-local-llm/
      Cargo.toml  build.rs
      permissions/default.toml
      src/{lib.rs,models.rs,desktop.rs,mobile.rs}
      android/{build.gradle.kts, settings.gradle, src/main/AndroidManifest.xml,
               src/main/java/app/pidroid/plugins/localllm/{LocalLlmPlugin.kt,LlmEngineHost.kt}}
      guest-js/index.ts
      README.md
src/
  local-llm/catalog.ts                # static model catalog (shared UI + worker)
  local-llm/__tests__ → tests/local-llm-catalog.test.ts
  agent/local-llm/request-mapping.ts  # pi-ai context → LocalLlmRequest
  agent/local-llm/event-adapter.ts    # LlmEvent channel → AssistantMessageEventStream
  extensions-default/local-model-provider.ts
  ui/LocalModelSection.tsx            # Settings section
tests/
  local-llm-request-mapping.test.ts
  local-llm-event-adapter.test.ts
  local-llm-catalog.test.ts
  e2e/local-model-settings.spec.ts
  e2e/local-model-journey.spec.ts
  android/file-downloader.spec.ts
  android/local-llm.spec.ts
```

---

## Phase 1 — `tauri-plugin-file-downloader`

### Task 1: Scaffold the downloader plugin (Rust core, guest-js, wiring)

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/{Cargo.toml,build.rs,permissions/default.toml,src/lib.rs,src/models.rs,src/desktop.rs,src/mobile.rs,src/sha256.rs,guest-js/index.ts,README.md}`
- Modify: `src-tauri/Cargo.toml` (workspace + dependency), `src-tauri/src/lib.rs` (register plugin), `src-tauri/capabilities/default.json`, `tsconfig.json` + `vite.config.ts` + `vitest.config.ts` (path alias `@pidroid/plugin-file-downloader` → `src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts`)
- Test: `src-tauri/plugins/tauri-plugin-file-downloader/src/sha256.rs` (inline `#[cfg(test)]`)

**Interfaces:**
- Produces (JS, via guest-js): `startDownload(opts: {url: string; relativePath: string; headers?: Record<string,string>; allowMetered?: boolean}, onEvent: (e: DownloadEvent) => void): Promise<{downloadId: number}>`, `watchDownload(downloadId: number, onEvent): Promise<void>`, `listDownloads(): Promise<DownloadEntry[]>`, `cancelDownload(downloadId)`, `removeDownload(downloadId)`, `sha256(absolutePath: string): Promise<{hex: string}>`, `getDownloadsRoot(): Promise<{path: string}>`.
- Produces (types): `DownloadEvent = { downloadId: number; status: "running"|"paused"|"complete"|"failed"; bytesDownloaded: number; totalBytes: number; reason?: string; absolutePath?: string }`; `DownloadEntry` = same fields minus `reason`.
- Produces (Rust): plugin `init<R: Runtime>() -> TauriPlugin<R>`, plugin name `file-downloader`.

- [ ] **Step 1: Write the failing Rust test for sha256** — `src/sha256.rs`:

```rust
use sha2::{Digest, Sha256};
use std::io::Read;

pub fn sha256_file(path: &str) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn hashes_known_content() {
        let dir = std::env::temp_dir().join("pidroid-sha-test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            super::sha256_file(p.to_str().unwrap()).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
```

Start with only the test body present and `sha256_file` returning `Ok(String::new())` so the test fails first.

- [ ] **Step 2: Run** `cargo test -p tauri-plugin-file-downloader` (from `src-tauri/`). Expected: FAIL (wrong hash). Then complete the implementation above and re-run: PASS.

- [ ] **Step 3: Plugin crate scaffolding.** `Cargo.toml`:

```toml
[package]
name = "tauri-plugin-file-downloader"
version = "0.1.0"
edition = "2021"
links = "tauri-plugin-file-downloader"

[build-dependencies]
tauri-plugin = { version = "2", features = ["build"] }

[dependencies]
tauri = { version = "2" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "1"
sha2 = "0.10"
```

`build.rs`:

```rust
const COMMANDS: &[&str] = &[
    "start_download", "watch_download", "list_downloads", "cancel_download",
    "remove_download", "sha256", "get_downloads_root",
];
fn main() {
    tauri_plugin::Builder::new(COMMANDS).android_path("android").build();
}
```

`permissions/default.toml`:

```toml
[default]
description = "Default permissions for the file-downloader plugin"
permissions = [
  "allow-start-download", "allow-watch-download", "allow-list-downloads",
  "allow-cancel-download", "allow-remove-download", "allow-sha256",
  "allow-get-downloads-root",
]
```

`src/models.rs` — serde types matching the JS interface (`camelCase` rename):

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartDownloadRequest {
    pub url: String,
    pub relative_path: String,
    pub headers: Option<std::collections::HashMap<String, String>>,
    pub allow_metered: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEvent {
    pub download_id: i64,
    pub status: String, // "running" | "paused" | "complete" | "failed"
    pub bytes_downloaded: i64,
    pub total_bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub absolute_path: Option<String>,
}
```

`src/lib.rs` — commands delegate to `desktop.rs` / `mobile.rs` (`#[cfg(mobile)]` split, the standard Tauri plugin pattern). Desktop implementations of everything except `sha256` return `Err("UNSUPPORTED_PLATFORM: file-downloader is Android-only in v1".into())`. `sha256` is pure Rust on both. `get_downloads_root` goes through the desktop/mobile split: desktop computes `app.path().app_data_dir().join("downloads")`; mobile forwards to the Kotlin plugin, which owns the real root (`getExternalFilesDir(null)/downloads` — per the spec, `DownloadManager` cannot write to internal `app_data_dir`, so a Rust-side `app_data_dir()` value would be wrong on Android). `mobile.rs` uses `PluginHandle::run_mobile_plugin` with the same names in camelCase (`"startDownload"`, …) and forwards the `Channel<DownloadEvent>` argument (Tauri serializes JS/Rust channels across the mobile bridge natively — same mechanism `llm_request` relies on for its event channel).

- [ ] **Step 4: guest-js bindings** (`guest-js/index.ts`):

```ts
import { invoke, Channel } from "@tauri-apps/api/core";

export interface DownloadEvent {
  downloadId: number;
  status: "running" | "paused" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string;
  absolutePath?: string;
}
export type DownloadEntry = Omit<DownloadEvent, "reason">;

export async function startDownload(
  opts: { url: string; relativePath: string; headers?: Record<string, string>; allowMetered?: boolean },
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|start_download", { ...opts, onEvent: channel });
}

export async function watchDownload(downloadId: number, onEvent: (e: DownloadEvent) => void): Promise<void> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|watch_download", { downloadId, onEvent: channel });
}

export const listDownloads = () => invoke<DownloadEntry[]>("plugin:file-downloader|list_downloads");
export const cancelDownload = (downloadId: number) => invoke<void>("plugin:file-downloader|cancel_download", { downloadId });
export const removeDownload = (downloadId: number) => invoke<void>("plugin:file-downloader|remove_download", { downloadId });
export const sha256 = (absolutePath: string) => invoke<{ hex: string }>("plugin:file-downloader|sha256", { absolutePath });
export const getDownloadsRoot = () => invoke<{ path: string }>("plugin:file-downloader|get_downloads_root");
```

- [ ] **Step 5: Wire into the app.** In `src-tauri/Cargo.toml` add at the bottom:

```toml
[workspace]
members = ["plugins/tauri-plugin-file-downloader"]
```

and to `[dependencies]`: `tauri-plugin-file-downloader = { path = "plugins/tauri-plugin-file-downloader" }`. In `src-tauri/src/lib.rs` add `.plugin(tauri_plugin_file_downloader::init())` next to the existing `.plugin(...)` calls. Add `"file-downloader:default"` to `src-tauri/capabilities/default.json` permissions. Add the `@pidroid/plugin-file-downloader` alias to `tsconfig.json` `paths`, `vite.config.ts`, and `vitest.config.ts` (mirror how `@pidroid/widgets` is declared in all three).

- [ ] **Step 6: Verify** — from `src-tauri/`: `cargo check` and `cargo test -p tauri-plugin-file-downloader` PASS; from repo root: `npm run build` PASS (alias resolves, no unused imports).

- [ ] **Step 7: Commit** — `feat(downloader): scaffold tauri-plugin-file-downloader (Rust core, guest-js, wiring)`.

### Task 2: Android DownloaderPlugin + emulator spec

**Files:**
- Create: `…/tauri-plugin-file-downloader/android/build.gradle.kts`, `android/settings.gradle`, `android/src/main/AndroidManifest.xml`, `android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt`
- Create: `tests/android/file-downloader.spec.ts`
- Modify: `…/src/mobile.rs` (register the Android plugin class in `init`)

**Interfaces:**
- Consumes: guest-js API from Task 1 (spec drives it via the app webview).
- Produces: working Android implementation of every Task-1 command.

- [ ] **Step 1: Write the failing emulator spec first** (`tests/android/file-downloader.spec.ts`). Follow the structure of an existing spec (e.g. `tests/android/settings-persistence.spec.ts`) for boot/eval helpers from `tests/android/helpers`. Test body (drive guest-js through the page context):

```ts
// 1. serve a ~1 MB file from the Vite dev server (add tests/android/fixtures/download-1mb.bin,
//    generated in global-setup if missing: crypto.randomBytes(1MB) written once)
// 2. in-page: startDownload({url: "http://localhost:1420/@fs/.../download-1mb.bin",
//    relativePath: "test/download-1mb.bin"}, collect) → wait for status "complete"
// 3. assert: at least one "running" event with bytesDownloaded > 0; final event has
//    absolutePath; sha256(absolutePath) matches host-side hash of the fixture
// 4. listDownloads() contains the completed entry
// 5. start a second download of the same URL, cancelDownload(id) immediately →
//    listDownloads() no longer lists it as running; no "complete" event arrives
```

Run: `npx vitest run tests/android/file-downloader.spec.ts --config vitest.android.config.ts`. Expected: FAIL (`plugin file-downloader not found` — Android class not registered yet).

- [ ] **Step 2: Kotlin plugin.** `android/build.gradle.kts` (library module, plain — no PiDroid references):

```kotlin
plugins { id("com.android.library"); id("org.jetbrains.kotlin.android") }
android {
    namespace = "app.pidroid.plugins.downloader"
    compileSdk = 34
    defaultConfig { minSdk = 24 }
}
dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")
}
```

`DownloaderPlugin.kt` core (uses `applicationContext` only):

```kotlin
@TauriPlugin
class DownloaderPlugin(private val activity: Activity) : Plugin(activity) {
    private val ctx get() = activity.applicationContext
    private val dm get() = ctx.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
    private val root get() = File(ctx.getExternalFilesDir(null), "downloads")

    @Command
    fun startDownload(invoke: Invoke) {
        val args = invoke.parseArgs(StartArgs::class.java)
        val dest = File(root, args.relativePath)
        dest.parentFile?.mkdirs()
        val req = DownloadManager.Request(Uri.parse(args.url))
            .setDestinationUri(Uri.fromFile(dest))
            .setAllowedOverMetered(args.allowMetered ?: false)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE)
        args.headers?.forEach { (k, v) -> req.addRequestHeader(k, v) }
        val id = dm.enqueue(req)
        watch(id, invoke.getChannel("onEvent"))
        invoke.resolve(JSObject().put("downloadId", id))
    }
    // watch(): coroutine polling dm.query(Query().setFilterById(id)) every 500 ms,
    // mapping COLUMN_STATUS → running/paused/complete/failed, bytes columns → progress,
    // COLUMN_REASON → reason string, COLUMN_LOCAL_URI → absolutePath on complete;
    // stops on terminal status. watchDownload/listDownloads/cancelDownload/removeDownload
    // are query/remove wrappers over the same mapping.
}
```

Register in `src/mobile.rs` `init`: `api.register_android_plugin("app.pidroid.plugins.downloader", "DownloaderPlugin")`.

- [ ] **Step 3: Cleartext check.** The spec downloads from `http://localhost:1420`. `DownloadManager` honors the app's network-security policy. If the download immediately fails with a cleartext error, add to the **shadow** `src-tauri/android/app/src/main/AndroidManifest.xml` (debug behavior already permits the dev server for the WebView; only extend if the test proves it necessary): `android:usesCleartextTraffic="true"` on `<application>`. Document whichever outcome in the spec file's comment header.

- [ ] **Step 4: Run the spec** until green: `npx vitest run tests/android/file-downloader.spec.ts --config vitest.android.config.ts`. Expected: PASS.

- [ ] **Step 5: Validation item 1 (spec §Validation 1).** Run `npm run android:init && npm run test:android:build` — the plugin's Gradle project must survive regeneration (Tauri injects plugin projects into `gen/android` config; the shadow-dir rsync must not clobber it). If the sync script overwrites the generated `settings.gradle`, fix `scripts/sync-android-sources.sh` to preserve Tauri's plugin includes and note it in the script comments.

- [ ] **Step 6: Commit** — `feat(downloader): Android DownloadManager implementation + emulator spec`.

---

## Phase 2 — `tauri-plugin-local-llm`

### Task 3: Scaffold the local-llm plugin (Rust core, guest-js, wiring)

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-local-llm/{Cargo.toml,build.rs,permissions/default.toml,src/lib.rs,src/models.rs,src/desktop.rs,src/mobile.rs,guest-js/index.ts,README.md}`
- Modify: `src-tauri/Cargo.toml` (workspace member + dep), `src-tauri/src/lib.rs`, `src-tauri/capabilities/default.json` (`"local-llm:default"`), tsconfig/vite/vitest aliases (`@pidroid/plugin-local-llm`)

**Interfaces:**
- Produces (JS): `loadModel(opts: {modelPath: string; backend: "auto"|"npu"|"gpu"|"cpu"; cacheDir?: string}): Promise<{activeBackend: "npu"|"gpu"|"cpu"}>`, `generate(request: LocalLlmRequest, onEvent: (e: LlmEvent) => void): Promise<void>`, `cancelGeneration(requestId: string)`, `unloadModel()`, `status(): Promise<{loaded: boolean; modelPath?: string; activeBackend?: string}>`.
- Produces (types — these exact names are consumed by Tasks 5–8):

```ts
export interface LlmToolDecl { name: string; description: string; parametersJsonSchema: string }
export interface LlmMessage { role: "user" | "assistant" | "toolResult"; text?: string; toolCallId?: string; toolName?: string; argsJson?: string; resultJson?: string }
export interface LocalLlmRequest { requestId: string; messages: LlmMessage[]; systemPrompt?: string; tools?: LlmToolDecl[]; maxTokens?: number; temperature?: number }
export type LlmEvent =
  | { type: "text_delta"; text: string }
  | { type: "tool_call"; id: string; name: string; argsJson: string }
  | { type: "usage"; promptTokens: number; completionTokens: number }
  | { type: "done" }
  | { type: "error"; message: string };
```

- [ ] **Step 1: Scaffold** exactly as Task 1 Steps 3–5, with `COMMANDS = ["load_model","generate","cancel_generation","unload_model","status"]`, plugin name `local-llm`, camelCase mobile calls (`"loadModel"`, …), all desktop impls returning `Err("UNSUPPORTED_PLATFORM: local-llm is Android-only in v1")` except `status` (returns `{loaded:false}`), and `src/models.rs` mirroring the TS types above with `#[serde(rename_all = "camelCase")]` and `#[serde(tag = "type", rename_all = "snake_case")]` for `LlmEvent`.

- [ ] **Step 2: Verify** `cargo check` + `npm run build`. PASS.

- [ ] **Step 3: Commit** — `feat(local-llm): scaffold tauri-plugin-local-llm (Rust core, guest-js, wiring)`.

### Task 4: Kotlin LiteRT-LM engine host

**Files:**
- Create: `…/tauri-plugin-local-llm/android/build.gradle.kts` (+ `settings.gradle`), `android/src/main/AndroidManifest.xml`, `android/src/main/java/app/pidroid/plugins/localllm/LocalLlmPlugin.kt`, `…/LlmEngineHost.kt`
- Modify: `…/src/mobile.rs` (`register_android_plugin("app.pidroid.plugins.localllm", "LocalLlmPlugin")`)

**Interfaces:**
- Consumes: Task 3 command/args/event shapes.
- Produces: real Android inference. `LlmEngineHost` owns `Engine` + one `Conversation` + ingested-prefix state; `LocalLlmPlugin` is the thin `@TauriPlugin` adapter.

- [ ] **Step 1: Pin the LiteRT-LM API.** Add to `android/build.gradle.kts` dependencies: `implementation("com.google.ai.edge.litertlm:litertlm-android:<latest on Google Maven>")` (pin the exact version; record it in the plugin README). Open the packaged API (or `docs/api/kotlin/getting_started.md` in google-ai-edge/LiteRT-LM at that version) and confirm the exact names used below — `EngineConfig(modelPath, backend, cacheDir)`, `Backend.CPU()/GPU()/NPU(nativeLibraryDir)`, `ConversationConfig(tools, automaticToolCalling)`, `OpenApiTool`, `Content.ToolResponse`, `sendMessageAsync(...): Flow<...>`. Adjust the host code to the real signatures — the emulator spec in Task 5 is the arbiter.

- [ ] **Step 2: `LlmEngineHost.kt`** (no Tauri types — pure LiteRT-LM adapter, unit of the conversation-state rule from spec §Conversation-state mapping):

```kotlin
class LlmEngineHost(private val appContext: Context) {
    private var engine: Engine? = null
    private var conversation: Conversation? = null
    private var ingested: List<LlmMessageKey> = emptyList() // (role, hash of content)
    var activeBackend: String? = null; private set

    fun load(modelPath: String, backend: String, cacheDir: String?): String {
        val order = when (backend) {
            "auto" -> listOf("npu", "gpu", "cpu"); else -> listOf(backend)
        }
        for (b in order) {
            try {
                engine = Engine(engineConfig(modelPath, b, cacheDir)).also { it.initialize() }
                activeBackend = b; conversation = null; ingested = emptyList()
                return b
            } catch (e: Exception) { lastError = e }
        }
        throw lastError!!
    }

    // generate(request, emit): if request.messages is an extension of `ingested`,
    // append only the delta to `conversation`; else rebuild conversation from
    // scratch (ConversationConfig(tools = request.tools.map { openApiTool(it) },
    // automaticToolCalling = false)) and replay all messages. toolResult messages
    // append as Content.ToolResponse. Collect the response flow; forward text
    // deltas / tool calls / usage to `emit`; terminal "done" or "error".
    // cancel(requestId): cancel the collecting coroutine's Job.
}
```

`LocalLlmPlugin.kt` maps `@Command` invokes to the host (parse args, `invoke.getChannel("onEvent")`, `channel.send(JSObject …)`), runs `load`/`generate` on `Dispatchers.Default`, keys running jobs by `requestId`. NPU backend passes `appContext.applicationInfo.nativeLibraryDir`. `android/src/main/AndroidManifest.xml` carries the GPU `<uses-native-library android:name="libOpenCL.so" android:required="false"/>` entries from the LiteRT-LM Android guide (merged automatically).

- [ ] **Step 3: Compile check** — `npm run android:init && npm run test:android:build`. Expected: builds (behavior verified in Task 5).

- [ ] **Step 4: Commit** — `feat(local-llm): Kotlin LiteRT-LM engine host (backend fallback, prefix-delta conversation state)`.

### Task 5: Emulator spec against a real tiny model

**Files:**
- Create: `tests/android/local-llm.spec.ts`
- Modify: `tests/android/global-setup.ts` (model cache + adb push)

**Interfaces:**
- Consumes: guest-js `loadModel`/`generate` (Task 3), Kotlin host (Task 4).

- [ ] **Step 1: Model provisioning in global-setup.** Pin the exact `.litertlm` file of `litert-community/Qwen3-0.6B` on Hugging Face (list the repo files via `https://huggingface.co/api/models/litert-community/Qwen3-0.6B` at implementation time; record filename + sha256 as constants). In `global-setup.ts`: if `$HOME/.cache/pidroid-test-models/<file>` is missing, `curl -L` it (fail with a clear message if offline); verify sha256; `adb push` to the app's downloads root (`/storage/emulated/0/Android/data/app.pidroid/files/downloads/models/qwen3-0.6b/<file>`; if adb can't write there on this API level, push to `/data/local/tmp` and `adb shell run-as app.pidroid cp` — debug builds allow run-as).

- [ ] **Step 2: Write the failing spec** (`tests/android/local-llm.spec.ts`):

```ts
// 1. loadModel({modelPath: <pushed path>, backend: "cpu"}) → resolves {activeBackend: "cpu"}
//    (allow generous timeout; engine init can take ~10 s)
// 2. generate({requestId: "t1", messages: [{role: "user", text: "Reply with exactly: pidroid"}],
//    maxTokens: 16}, collect) → at least one text_delta event; a "done" event; the
//    concatenated text is non-empty
// 3. tool-call round-trip: generate with tools = [{name: "get_time", description:
//    "Get current time", parametersJsonSchema: '{"type":"object","properties":{}}'}]
//    and a user message "Call the get_time tool." → expect one {type:"tool_call",
//    name:"get_time"} event; then send a follow-up generate whose messages append
//    {role:"toolResult", toolCallId, toolName:"get_time", resultJson:'{"time":"12:00"}'}
//    → completes with text_delta + done (prefix-delta fast path exercised)
// 4. cancelGeneration mid-stream → stream ends without "done" (error or silence ok, no hang)
```

Run: FAIL. Iterate on Task 4's Kotlin until PASS. Tool-call assertions may need prompt tuning for a 0.6B model — the assertion is that the plumbing round-trips, so if the model won't call tools reliably, relax step 3 to drive `Conversation` with a forced tool-choice option if the API offers one, and document the choice in the spec comments; do NOT fake the event.

- [ ] **Step 3: Run the full Android suite** (`npm run test:android`) — no regressions, no OPFS canary output.

- [ ] **Step 4: Commit** — `test(local-llm): emulator spec against real Qwen3-0.6B (load, stream, tool round-trip, cancel)`.

---

## Phase 3 — Worker provider

### Task 6: Model catalog

**Files:**
- Create: `src/local-llm/catalog.ts`
- Test: `tests/local-llm-catalog.test.ts`

**Interfaces:**
- Produces:

```ts
export interface LocalModelEntry {
  id: string;                 // e.g. "qwen3-0.6b"
  name: string;               // display name
  url: string;                // direct .litertlm download URL
  fileName: string;           // final path segment under downloads/models/<id>/
  sizeBytes: number;
  sha256: string;
  requiresHfToken: boolean;
  toolCalling: boolean;
  backends: ("npu" | "gpu" | "cpu")[];
  contextWindow: number;
}
export const LOCAL_MODEL_CATALOG: LocalModelEntry[];
export function modelRelativePath(e: LocalModelEntry): string; // `models/${id}/${fileName}`
```

- [ ] **Step 1: Failing test** (`tests/local-llm-catalog.test.ts`): every entry has an `https://huggingface.co/` URL, 64-hex sha256, positive size, unique id; `modelRelativePath` composes as specified; at least one entry with `toolCalling: true` and `backends` including `"cpu"`.
- [ ] **Step 2:** Populate the catalog by querying the HF API at implementation time for exact filenames/sizes/hashes: `litert-community/Qwen3-0.6B`, `litert-community/Qwen3-8B`, `litert-community/gemma-4-E2B-it-litert-lm`, and the TPU-optimized Gemma 4 Pixel-10 artifact (spec §Validation 3 — include it with `requiresHfToken: true` if gated; if its location can't be confirmed, ship without it and record that in the spec's validation log). Run test: PASS.
- [ ] **Step 3: Commit** — `feat(local-llm): static model catalog`.

### Task 7: Request mapping + event adapter (pure modules, heavily unit-tested)

**Files:**
- Create: `src/agent/local-llm/request-mapping.ts`, `src/agent/local-llm/event-adapter.ts`
- Test: `tests/local-llm-request-mapping.test.ts`, `tests/local-llm-event-adapter.test.ts`

**Interfaces:**
- Consumes: `LocalLlmRequest`/`LlmEvent`/`LlmToolDecl` types from `@pidroid/plugin-local-llm` (Task 3); pi-ai types from `@earendil-works/pi-ai` (`Model`, `Context`, `AssistantMessageEventStream` — confirm exact exported names in `node_modules/@earendil-works/pi-ai/dist/types.d.ts` before writing; the tests pin them).
- Produces: `toLocalLlmRequest(context: Context, opts: {requestId: string; maxTokens?: number}): LocalLlmRequest` and `pumpEventsToStream(stream: ReturnType<typeof createAssistantMessageEventStream>): (e: LlmEvent) => void`.

- [ ] **Step 1: Read the contract.** Open `node_modules/@earendil-works/pi-coding-agent/docs/custom-provider.md` ("Custom Streaming API") and `node_modules/@earendil-works/pi-ai/dist/types.d.ts` — record the exact `AssistantMessageEvent` union members for text deltas, tool-call start/delta/end, usage, done, and error. The adapter and its tests use those exact names; do not guess.
- [ ] **Step 2: Failing tests for `toLocalLlmRequest`:** system prompt carried over; user/assistant text messages mapped in order; pi-ai tool definitions → `LlmToolDecl` with `parametersJsonSchema` as a JSON string; pi-ai tool-result messages → `{role: "toolResult", toolCallId, toolName, resultJson}`; images/attachments (if present in context) are dropped with a single warning marker in the request (v1 is text-only).
- [ ] **Step 3: Failing tests for `pumpEventsToStream`:** feed a scripted `LlmEvent` sequence (`text_delta`×2, `tool_call`, `usage`, `done`) and assert the emitted pi-ai event sequence, including that `tool_call.argsJson` surfaces through pi-ai's tool-call events with valid JSON; `{type:"error"}` produces the pi-ai stream error path (stream settles rejected/errored, no hang); events after `done` are ignored.
- [ ] **Step 4:** Implement both modules; run `npx vitest run tests/local-llm-request-mapping.test.ts tests/local-llm-event-adapter.test.ts` → PASS.
- [ ] **Step 5: Commit** — `feat(local-llm): pi-ai request mapping and event-stream adapter`.

### Task 8: `pidroid-local` provider extension + registration

**Files:**
- Create: `src/extensions-default/local-model-provider.ts`
- Modify: `src/agent/worker.ts` (add to the `OPFSResourceLoader` built-in factory list), `src-tauri/src/service_ipc.rs` (extend the command-coverage doc comment with the two plugins' commands)
- Test: `tests/local-model-provider.test.ts`

**Interfaces:**
- Consumes: Task 6 catalog, Task 7 modules, guest-js `generate` (invoked through the worker's proxied `invoke` — Channel markers already cross `worker-tauri-proxy`/`worker-tauri-host`, no proxy changes needed), pi-coding-agent `pi.registerProvider` (shape per `src/extensions-default/anthropic-oauth-provider.ts` and the test-seam provider in `worker.ts`).
- Produces: extension factory `localModelProviderFactory(deps: { invoke: InvokeFn })` registering provider id `pidroid-local` with `streamSimple` and one `models` entry per catalog item (`id`, `name`, `contextWindow`, zero cost, `api` omitted — custom transport).

- [ ] **Step 1: Failing test:** instantiate the factory with a mock `pi` capturing `registerProvider` and a mock `invoke` that replays a scripted `LlmEvent` sequence into the passed Channel; call the registered `streamSimple` with a minimal context; assert the returned stream yields the adapted events and that `invoke` was called with `plugin:local-llm|generate` and a well-formed `LocalLlmRequest` (lazy `loadModel` invoked first with `modelPath` = downloads root + `modelRelativePath(entry)` and `backend: "auto"`, only on first call).
- [ ] **Step 2:** Implement the extension; register it in `worker.ts` with `capabilities: []` (transport goes through the Tauri proxy, not `fetch`; follow the registration-comment style of `anthropic-oauth`). `streamSimple` errors (model file missing, UNSUPPORTED_PLATFORM on desktop) must surface as readable pi-ai stream errors ("Download this model in Settings → Local model" / "On-device models require Android").
- [ ] **Step 3:** Update the `service_ipc.rs` doc-comment command list with `plugin:file-downloader|*` and `plugin:local-llm|*` (dispatch goes through the same main-webview `on_message` path that already carries `stronghold` plugin commands; the capabilities additions from Tasks 1/3 are the ACL). Spec §Validation 2 (dispatch with Activity destroyed) is checked on-device in Task 12.
- [ ] **Step 4:** `npm test` green; then run the two existing Android boot specs (`npx vitest run tests/android/boot.spec.ts --config vitest.android.config.ts`) to confirm worker boot with the new extension registered.
- [ ] **Step 5: Commit** — `feat(local-llm): pidroid-local provider extension wired into worker`.

---

## Phase 4 — UI, journeys, docs

### Task 9: Settings "Local model" section

**Files:**
- Create: `src/ui/LocalModelSection.tsx`
- Modify: `src/ui/SettingsView.tsx` (render the section; follow the existing section markup/styles)
- Test: covered by Task 10 Playwright (component has no vitest layer per repo policy — UI is E2E-tested)

**Interfaces:**
- Consumes: catalog (Task 6), downloader guest-js (Task 1), local-llm guest-js `status` (Task 3), `setCredential`/`getCredential`/`removeCredential` from `src/lib/auth.ts` (HF token stored under provider id `"huggingface"`).
- Produces: per-catalog-entry UI states: not-downloaded (Download button; metered warning with size) → downloading (progress bar from `DownloadEvent`s, Cancel) → verifying (sha256 vs catalog; mismatch ⇒ delete + "Corrupt download, retry") → ready (Delete; "Active backend: npu/gpu/cpu" badge when `status()` reports this model loaded). Token input row (masked, saved via `setCredential("huggingface", token)`) shown only when any `requiresHfToken` entry exists; gated downloads pass `Authorization: Bearer <token>` in `startDownload` headers. On mount, `listDownloads()` + `watchDownload` re-attach to in-flight downloads (survives app restarts — the DownloadManager kept going).

- [ ] **Step 1:** Implement the section (plain React, existing Settings styles; no new dependencies).
- [ ] **Step 2:** `npm run build` green (strict TS). Manual smoke in `npm run dev` is expected to show UNSUPPORTED_PLATFORM errors — fine, assertions come from Task 10 mocks.
- [ ] **Step 3: Commit** — `feat(local-llm): Settings Local model section (download, verify, token, backend badge)`.

### Task 10: Playwright E2E for the Settings flows

**Files:**
- Create: `tests/e2e/local-model-settings.spec.ts`
- Modify: `tests/e2e/fixtures/tauri-mock.ts` (mock handlers for `plugin:file-downloader|*` and `plugin:local-llm|*`, incl. scripted Channel event playback for `start_download`/`watch_download`)

- [ ] **Step 1: Write failing specs:** happy path (Download → running events advance the progress bar → complete → verifying (mock `sha256` returns catalog hash) → ready); failure path (`status:"failed"`, `reason:"ENOSPC"` shown, retry available); corrupt path (mock `sha256` mismatch → entry back to not-downloaded with error notice); cancel path; token row (saved token echoed masked on reload via mocked stronghold; download for a `requiresHfToken` entry includes the Authorization header in the mock's captured args); restart re-attach (mock `list_downloads` reports a running download on load → progress resumes without user action).
- [ ] **Step 2:** Iterate to green: `npm run test:e2e` (with `PIDROID_PW_CHROMIUM_PATH` set per AGENTS.md in this sandbox).
- [ ] **Step 3: Commit** — `test(local-llm): Playwright coverage for Settings local-model flows`.

### Task 11: Journey test — set up local model, use it in chat

**Files:**
- Create: `tests/e2e/local-model-journey.spec.ts` (journey layer is required: Settings state affects Chat behavior)

- [ ] **Step 1: Write the journey first (it is the acceptance criterion):** with tauri-mock scripted — download+verify a model in Settings → select `pidroid-local`'s model in the model picker → switch to chat → send a message → mocked `plugin:local-llm|generate` streams `text_delta`s → assistant message renders streamed text; then a scripted `tool_call` for the todo tool round-trips (tool executes, follow-up generate receives the toolResult message — assert via the mock's captured second request). Cover the unmount/remount rule: navigate away from chat and back; the selected local model persists.
- [ ] **Step 2:** Iterate to green (`npm run test:e2e`).
- [ ] **Step 3: Commit** — `test(local-llm): end-to-end journey from Settings setup to chat usage`.

### Task 12: Device validation, docs, full verification

**Files:**
- Modify: `AGENTS.md` (architecture paragraph: plugins dir + local provider; commands section unchanged), `docs/superpowers/specs/2026-07-24-local-llm-litert-design.md` (append a short "Validation results" section resolving §Validation 1–4)
- Create: `docs/architecture/local-llm.md` (one page: plugin boundaries, provider seam, conversation-state rule, model storage path, test-model provisioning)

- [ ] **Step 1: On-device validation (Pixel 10 Pro, manual, results recorded in the spec):** TPU/GPU backend init for the Gemma entry (`activeBackend` badge), throughput note for a representative agentic prompt, and spec §Validation 2 — start the foreground service, kill the main Activity (`adb shell am kill` scenario per `docs/architecture/foreground-service.md`), confirm plugin commands still dispatch from the service WebView.
- [ ] **Step 2: Full verification:** `npm run build` && `npm test` && `npm run test:e2e` && `npm run test:android` && `cargo test` (from `src-tauri/`) — all green, evidence before completion claims.
- [ ] **Step 3: Docs** written; **Commit** — `docs(local-llm): architecture page + spec validation results`; push the branch.
