# Survey of the current PiDroid codebase (main, 2026-11-21)

This is a fact report from a subagent that read the current repo. It contains no architecture proposals. The current app is Tauri 2, with React 19 UI and `@earendil-works/pi-coding-agent` 0.80.10 running in a Web Worker inside the Android WebView.

## 1. Hard-won lessons

**[A]** = caused by the current design (a Node agent in a WebView worker, on Tauri). **[ANY]** = would bite any Android agent app.

- **[ANY]** Android System WebView has no SharedArrayBuffer (Chromium 134, 148), so `Atomics.wait` can't make async calls sync. JSPI requires WebView 137 or later.
- **[A]** pi `SessionManager` uses `fs.writeFileSync`, so sessions live in OPFS sync handles.
  - Files from a previous run must be "primed" before a sync read.
  - A missed prime fails silently: upstream try/catch swallows it, and the session is dropped.
- **[A]** Wry injects `__TAURI_INTERNALS__` only into the main document. Workers have no Tauri IPC, so a postMessage proxy was needed.
- **[ANY-WebView]** WebView 148 rejects workers spawned from inside a worker. The QuickJS engine worker is spawned from the main thread and its port is transferred.
- **[ANY]** Android kills background processes, so a foreground service is needed.
  - **[A]** Because the agent lives in a WebView, the service hosts a hidden WebView via `TYPE_APPLICATION_OVERLAY`. That needs the manual SYSTEM_ALERT_WINDOW grant. Without it, attaching fails silently, with a 15 s fallback.
- **[A]** IPC from the service WebView via the Activity broke when the Activity was destroyed. It was rewritten as JNI direct dispatch into Rust.
- **[A]** A Tauri `Channel` evals into the WebView captured when the channel was created, so it misroutes for the service WebView. Streaming was redone as pull commands plus a length-prefixed binary envelope.
- **[A]** Tauri Android IPC can't send raw binary, and the JNI hop is strings only. Binary is base64-wrapped.
- **[ANY-JNI]** `FindClass` from a Tokio thread uses the system class loader. The pending Java exception plus thread detach kills the process. Fixed with a cached app class loader (`jni_util.rs`).
- **[ANY]** R8 strips methods that only JNI calls; keep rules are needed.
- **[ANY]** Intent extras share a 1 MB Binder buffer, which crashed export. Use a FileProvider `content://` URI from the cache dir, never `root-path`.
- **[ANY-Tauri]** tao#1217: VIEW intents (deep links) panic. Worked around with Kotlin `MainActivity` overrides.
- **[ANY-Tauri]** COOP/COEP security headers crash Tauri Android at start.
- **[ANY-Tauri]** The `directories` crate returns None on Android, so paths are hardcoded.
- **[ANY-Tauri]** A Tauri plugin can't hold custom Kotlin that references the generated `TauriActivity`, hence a "shadow dir" rsync.
- **[ANY-Tauri]** A new plugin command must be registered in three places. Missing one gives a misleading runtime "not allowed" error.
- **[ANY]** Stronghold deadlocks under concurrent callers, so it was vendored and patched. Argon2 costs about 30 s per save on the emulator.
- **[ANY]** LiteRT-LM 0.14 needs Kotlin 2.4 (K2) and coroutines 1.11 at runtime. Compiling with Kotlin 1.9 builds, then crashes in `generate()` with `NoSuchMethodError`.
- **[ANY]** The NPU dispatch `.so` must be extracted to `nativeLibraryDir` (`useLegacyPackaging=true`).
- **[ANY]** DownloadManager can't write internal storage, can't resume a forced-metered download, and has a fixed notification. It was replaced by a custom UIDT (user-initiated data transfer job) engine in a separate `:downloader` process, because a Task-Manager "Stop" kills the job's process. minSdk is 34.
- **[ANY-QuickJS]** The quickjs-emscripten asyncify variant crashes on the second sequential host call. Use the sync variant with `newFunction` plus `newPromise`.
- **[A]** The CSP (`connect-src 'self'`) forces all egress through Rust, which is a security win.
- **[A]** The CSP has no `unsafe-eval`, yet extensions load via `new Function`. User extensions are believed broken on Android (unresolved).
- **[A]** pi needs about 20 Node stub modules (about 1.5k LOC) and deep `dist/` imports. Photon image resize fails because `createRequire` is stubbed.
- **[ANY]** Emulator CI needed WebView ≥137 (a bundled APK, flaky). "Unit tests green, Android red" happened repeatedly.
- **[A]** Worker cold boot takes about 3 s.

## 2. Reusable components

- **`tauri-plugin-file-downloader`** (Kotlin plus Rust, about 4k LOC Kotlin and 670 Rust). UIDT job with OkHttp Range/If-Range resume, persistence, network classification, notification actions, orphan sweep, path-validated sha256. Self-contained; uses `applicationContext` only.
- **`tauri-plugin-local-llm`** (about 2.7k LOC). LiteRT-LM host (`LiteRtLmEngineHost.kt`, 1551 lines): NPU→GPU→CPU fallback, KV-cache prefix-delta, thought channel, MTP flag, constrained decoding, SoC probe.
- **Rust security core** (`src-tauri/src/`):
  - `fs_bridge.rs` (656): canonicalising sandbox.
  - `approval_policy.rs` (263).
  - `net_fetch.rs` (1275): per-origin approval, manual redirects with re-approval and credential stripping, pull streaming.
  - `oauth_window.rs`: token-endpoint allowlist.
  - `extension_pins.rs`: SHA-256 pins.
  - `mount/` (about 800): mount registry.
  - `jni_util.rs`, `exports.rs`, `share.rs`.
- **OAuth** (TypeScript, about 1.3k): PKCE, CSRF state, refresh-rotation dedup, provider registry, Anthropic flow.
- **JS tool** (about 3.4k TS): QuickJS sandbox exposing WHATWG fetch, streams, Blob, FormData and AbortSignal, behind a `JsEngine` interface.
- **Foreground service:** `AgentService.kt` (908), `service_ipc.rs` (685). Tightly coupled to the hidden-WebView design.
- **A2UI:** `@a2ui/react` / `web_core` 0.10 (protocol v0.9), catalog `urn:pidroid:catalog:v1`, 13 components plus ProgressBar. The worker-side widget builder library is `@pidroid/widgets`.

## 3. Security model as implemented

- Rust enforces the sandbox root (`app_data_dir`): reject `..`, canonicalise, then re-check the symlink leaf.
- Approval is required for writes to extensions, settings and exports.
- LLM egress is allowed only to the active provider's hosts.
- `net_fetch`: per-origin approval, every redirect hop re-checked. **There is no SSRF / private-range filtering.**
- An extension load needs a hash pin stored outside agent-reachable mounts.
- **Not boundaries:** the OPFS mount policy (enforced in the worker) and capability manifests. A compromised worker can mint pins, because the IPC proxy has no command allowlist.
- Credentials live in a Stronghold vault (Argon2) and are scrubbed from session JSONL.

## 4. On-device LLM

- LiteRT-LM 0.14. Catalog: Qwen3-0.6B (self-converted, Jinja-preserving), Qwen3-8B, Gemma-4-E2B/E4B. Variants per SoC.
- **Provider seam:** an extension registers provider `pidroid-local`, and `streamSimple` invokes the plugin's `generate`. If the call is rejected before any events arrive, it still settles the stream with an error, so the loop doesn't hang.
- **Prefix-delta rule:**
  - Keep one live conversation plus a record of the ingested prefix.
  - If the new history extends that prefix, send only the delta; otherwise replay.
  - Refuse the fast path if the turn had thought-channel content (thinking is dropped on replay, which trips "rendered template does not start with previous").
- **Lessons:**
  - Stripped-template artifacts ignore `enable_thinking` and emit tool calls as text, so use only Jinja-preserving conversions.
  - Stop tokens are mis-declared, so an app-side stop scanner cancels the generation to purge the KV cache.
  - Each backend init attempt costs about 10 s; probe first.
  - Qwen3-0.6B uses about 980 MB of RAM. `cache_length` is 2048.
  - On-device throughput was never measured.

## 5. Code execution

- The `javascript` tool runs QuickJS-WASM (sync variant) in a dedicated worker.
- Limits: 64 MB memory, 60 s default timeout (300 s max), 64 KB output caps.
- Host APIs: fs (read/write/readdir/stat/exists/mkdir/glob), with the same approvals as the agent's own file tools, and fetch routed through Rust.
- bash/WASI (about 4.7k LOC plus 11 MB of WASM) was retired.

## 6. Skills and extensions

- Loaded from OPFS: `skills/<n>/SKILL.md`, `prompts`, `extensions/*.js`.
- An extension must be one pre-bundled CommonJS file, with no TypeScript, npm or multi-file support. It is run via `new Function` after a pin check.
- **What broke:** deep imports, the CSP versus `new Function`, silent priming misses, and Photon. A load-time esbuild-wasm (about 10 MB) was explored but not built.

## 7. UX weaknesses

- Deliberate terminal look: monospace, dark-only, tiny padding.
- Four peer tabs, including Diagnostics.
- Model and thinking level can only be changed in Settings.
- A three-line telemetry footer.
- Slash commands are the main command surface, and session actions are hidden behind long-press.
- A linear transcript (no branch UI).
- Images only via paste.
- Enter-to-send on a soft keyboard.
- Monolithic settings.
- A modal approval for each origin and each write.
- A manual overlay-permission grant for background mode.
- About 3 s cold boot.
