# Local on-device LLM via LiteRT-LM — design

**Status:** Draft for review (2026-07-24)
**Scope:** Android-first (validated on Pixel 10 Pro). v1 ships Android only; the plugin boundaries are chosen so desktop/iOS implementations can be added later without reworking the worker or UI layers.

## Goal

Let PiDroid run pi-coding-agent against a model executing entirely on-device, with a
path to GPU/NPU acceleration on Google Tensor (Pixel 10), including full tool
calling so the agentic loop works offline.

## Decisions

1. **Inference engine: LiteRT-LM** (`com.google.ai.edge.litertlm:litertlm-android`,
   Google Maven). Chosen over llama.cpp/GGUF because it is the only runtime with a
   supported acceleration path on Google Tensor: automatic backend fallback
   NPU (Edge TPU) → GPU (OpenCL) → CPU, with TPU-optimized Gemma `.litertlm`
   builds deployable on Pixel 10. Its Kotlin API supports function calling with
   constrained decoding, `automaticToolCalling = false` (caller-executed tools),
   and JSON-schema tool declarations (`OpenApiTool`) — a 1:1 fit for pi-ai's tool
   model. (llama.cpp remains a possible future *additional* provider; nothing in
   this design precludes it.)
2. **Two new Tauri mobile plugins**, not shadow-dir code:
   - `tauri-plugin-file-downloader` — generic background file downloads.
   - `tauri-plugin-local-llm` — LiteRT-LM engine host.
   The 2026-05-20 shadow-dir decision reverted a plugin because *those* Kotlin
   files (`MainActivity`, `AgentService`) reference Gradle-generated app-module
   types (`TauriActivity`, `WryActivity`, `Rust`) and cannot live in a library
   module. Neither new plugin touches generated types, so the standard Tauri
   mobile-plugin mechanism (Rust crate + bundled Kotlin library module, manifest
   merge, Maven deps in the plugin's own `build.gradle.kts`) applies cleanly.
   The shadow dir stays for the existing Activity/Service files.

   **Plugin self-containment (future standalone release).** Each plugin is an
   independent unit inside this repo, structured for later extraction into a
   standalone project:
   - Own workspace crate under `src-tauri/plugins/<name>/` with the standard
     Tauri plugin layout: Rust core, `android/` as an independent Gradle
     library project (wired into the generated app by Tauri's build system,
     not by the shadow-dir sync), `guest-js/` for the typed JS bindings, own
     `permissions/` definitions, own README.
   - No coupling to PiDroid in either direction: the app depends on each
     plugin's public Rust/JS API only, and plugin Kotlin uses
     `applicationContext` only — no references to PiDroid's Activity/Service
     classes or Gradle-generated types.
   - Anything PiDroid-specific (model catalog, Settings UI, worker provider,
     service-IPC allowlisting) lives in the app, never in a plugin.
3. **Downloads use Android `DownloadManager`** behind the downloader plugin.
   OS-managed: survives app death (no foreground-service dependency), resumes
   interrupted transfers automatically (servers must support ranges; Hugging
   Face does), supports custom headers (needed for gated models), and handles
   metered-network policy. The plugin API is model-agnostic — it moves
   `(url, headers) → file` and knows nothing about LLMs.
4. **Model catalog is a static TS list** in the app (not in either plugin):
   id, display name, HF URL, size, sha256, backend hints, tool-calling flag.

## Plugin 1: `tauri-plugin-file-downloader`

Location: `src-tauri/plugins/tauri-plugin-file-downloader/` (workspace crate with
`android/` Kotlin library module).

JS/Rust API (all platforms; Android implemented in v1, others return
`UNSUPPORTED_PLATFORM`):

- `startDownload({ url, relativePath, headers?, allowMetered? }) → { downloadId }`
  Destination is always relative to the app-scoped downloads root
  (`context.getExternalFilesDir(null)/downloads/` on Android — `DownloadManager`
  cannot write to internal `app_data_dir`; consumers receive the absolute path
  on completion and read from there).
- `listDownloads() → [{ downloadId, relativePath, status, bytesDownloaded, totalBytes }]`
  (running + completed; backed by `DownloadManager.query()` so state survives
  process restarts).
- `cancelDownload({ downloadId })` / `removeDownload({ downloadId })` (cancel also
  deletes partial data via `DownloadManager.remove()`).
- Progress/completion events on a Tauri `Channel`: `{ downloadId, status:
  "running" | "paused" | "complete" | "failed", bytesDownloaded, totalBytes,
  reason?, absolutePath? }`. Kotlin polls `query()` on a coroutine (~500 ms) while
  active and listens for `ACTION_DOWNLOAD_COMPLETE` broadcasts.
- `sha256({ absolutePath }) → { hex }` — implemented in the plugin's Rust core
  (streaming, works on all platforms) so callers can verify integrity before use.

Kotlin side uses `applicationContext` only (never the Activity) so commands keep
working when the main Activity is destroyed while the foreground-service WebView
hosts the worker.

## Plugin 2: `tauri-plugin-local-llm`

Location: `src-tauri/plugins/tauri-plugin-local-llm/` (workspace crate with
`android/` Kotlin library module depending on `litertlm-android`; GPU native-lib
`<uses-native-library>` entries live in the plugin's own manifest fragment and
merge automatically).

JS/Rust API:

- `loadModel({ modelPath, backend: "auto" | "npu" | "gpu" | "cpu", cacheDir?,
  visionBackend? }) → { activeBackend }` — creates the LiteRT-LM `Engine`
  (initialization can take ~10 s; runs off the main thread; NPU backend passes
  `applicationInfo.nativeLibraryDir`). `"auto"` tries NPU → GPU → CPU and
  reports what actually initialized.
- `generate(request, onEvent: Channel)` — request carries pi-ai's serialized
  conversation: `{ requestId, messages, tools?, systemPrompt?, maxTokens?,
  temperature? }`. Tools are JSON-schema declarations mapped to LiteRT-LM
  `OpenApiTool`s with `automaticToolCalling = false`. Events:
  `{ type: "text_delta" | "tool_call" | "usage" | "done" | "error", ... }`.
- `cancel({ requestId })`, `unloadModel()`, `status() → { loaded, modelPath,
  activeBackend }`.

### Conversation-state mapping (stateful engine ↔ stateless protocol)

pi-ai sends the full message history each request; a LiteRT-LM `Conversation`
holds KV-cache state. The Kotlin host keeps one live `Conversation` plus a
record of the message-prefix it has already ingested:

- If the incoming history extends the ingested prefix, append only the delta
  (fast path — preserves KV cache across agentic turns).
- Otherwise (edited history, new session, restart) tear down and replay the full
  history (correctness fallback; NPU/GPU prefill keeps this tolerable).
- Tool results append as `Content.ToolResponse`.

## Worker integration

A default extension (registered in the `OPFSResourceLoader` list alongside
`anthropic-oauth-provider`) calls:

```ts
pi.registerProvider("pidroid-local", {
  name: "On-device",
  streamSimple: (model, context, options) => { /* adapter */ },
  models: [/* entries for downloaded models, from the catalog + download state */],
})
```

`streamSimple` is the custom-transport seam: serialize context → invoke
`plugin:local-llm|generate` (through the existing worker-tauri-proxy) → adapt
Channel events to pi-ai's `AssistantMessageEventStream` (`text_delta`,
tool-call events, usage, `done`). No HTTP, no `llm_request`, no
`provider_hosts` change. The model appears in `SettingsView`'s picker via
`ModelRegistry` automatically.

The new plugin commands must be added to the service-IPC allowed-command
coverage (see `service_ipc.rs` header) so the worker works when hosted in the
foreground-service WebView.

## Model catalog (v1)

| Model | Format | Backend | Tool calling | Notes |
|---|---|---|---|---|
| Gemma 4 (TPU-optimized, Pixel 10) | `.litertlm` | NPU→GPU→CPU | yes (constrained decoding) | flagship; HF-gated (license), needs bearer token |
| Gemma 4 E2B/E4B (`litert-community`) | `.litertlm` | GPU→CPU | yes | ungated fallback |
| Qwen3-0.6B / Qwen3-8B (`litert-community`) | `.litertlm` | GPU→CPU | yes (Qwen tool syntax) | community conversions; no TPU-optimized builds; 8B needs the Pro's 16 GB RAM |

Settings gains a "Local model" section: catalog list, download with progress
(via the downloader plugin), sha256 verification before first load, delete, HF
token entry for gated models, and an active-backend badge after load.

## Error handling

- Download failures surface `DownloadManager`'s failure `reason`; partial data
  is retained by the OS for resume, `cancel` discards it.
- sha256 mismatch → delete file, surface "corrupt download, retry".
- `loadModel` failures (OOM, unsupported backend) fall back per `"auto"` order
  and report the terminal error if CPU also fails; the provider surfaces it as
  a normal pi-ai stream error so the session shows a readable message.
- `generate` errors/cancellation map to the `error` event; the worker adapter
  translates to pi-ai stream errors (no silent drops).

## Testing

Per the three-layer policy (+ journey layer):

1. **Unit (vitest):** catalog validation; `streamSimple` adapter — request
   serialization (messages/tools/system prompt) and event-stream adaptation,
   including streamed tool-call arguments and error mapping; download-state
   reducer for the Settings UI.
2. **Playwright E2E:** Settings "Local model" journey with mocked plugin IPC —
   download → verify → load → model selectable; failure and resume states.
3. **Android emulator:** plugin plumbing spec — downloader round-trip against
   the local dev server (small file, progress events, cancel); local-llm
   `loadModel`/`generate` against a **tiny but real `.litertlm` model** on the
   CPU backend (smallest available, e.g. Qwen3-0.6B — never a fake fixture),
   asserting a streamed completion and a tool-call round-trip. The model file
   is downloaded once on the host, cached, and pushed to the emulator via
   `adb` in global setup so CI runs don't re-download it.
   **Carve-out:** the emulator has no NPU and unreliable GPU — NPU/GPU backend
   verification is manual on the Pixel 10 Pro and recorded in the PR
   description, not CI-gated.
4. **Journey test:** setting up a local model in Settings and then using it in
   a chat session (cross-tab state) — spec written before implementation.

## Validation items (resolve during implementation, before building on top)

1. Tauri mobile-plugin Gradle wiring must coexist with the shadow-dir rsync and
   survive `tauri android init` (plugin projects are referenced from generated
   Gradle config, which the sync script overwrites parts of — verify order).
2. Mobile-plugin command dispatch (`run_mobile_plugin`) must work from the
   service WebView's direct-Rust-dispatch path with the main Activity
   destroyed (both plugins use `applicationContext`, but the dispatch path
   itself needs a device test).
3. Confirm the TPU-optimized Gemma 4 artifact's license/gating and exact HF
   location; confirm `litertlm-android`'s minSdk against PiDroid's.
4. Measure prefill/decode throughput per backend on the Pixel 10 Pro with a
   representative agentic prompt (long system prompt + tools) to set the
   default model recommendation.

## Deferred

- Desktop/iOS implementations of both plugins (API shapes chosen for this).
- llama.cpp/GGUF as an additional provider.
- Delta-append KV-cache optimization beyond the prefix rule (e.g. cache
  snapshots across app restarts via `cacheDir`).
- Publishing the plugins as standalone crates.
- Multimodal input (LiteRT-LM supports it; PiDroid UI doesn't send images yet).

## Conversion knobs to evaluate (future)

We build the Qwen3-0.6B artifact ourselves (`scripts/model-conversion/`,
`litert-torch export_hf`) so the Jinja chat template is preserved — see
[`docs/architecture/local-llm.md`](../../architecture/local-llm.md). Current
settings: `use_jinja_template=True`, `cache_length=2048`, dynamic-INT8 weights
(`dynamic_wi8_afp32`), fp32 KV cache. Other `export_hf` knobs worth testing, in
rough order of expected value for an on-device coding agent:

- **`prefill_lengths`** (default `[128]`) — time-to-first-token. A 2048-token
  prompt ingests in 16 prefill passes at 128; raising to 256/512 means fewer
  passes → faster TTFT on longer prompts, at more compute/memory per pass. Cheap
  to A/B. Google's Gemma benchmarks use 1024 prefill.
- **Baked sampler defaults** (`sampler_top_p` / `sampler_top_k` /
  `sampler_temperature`, default unset) — the app forwards `temperature` but NOT
  top-p/top-k, so those fall to the artifact's defaults. Baking Qwen3's
  recommended values (thinking: temp 0.6 / top_p 0.95 / top_k 20) may improve
  output quality. Low effort, uncertain payoff; verify the app doesn't already
  override them per-request.
- **`quantization_recipe` → INT4** (e.g. the community `qwen3_0_6b_mixed_int4`
  scheme) — ~halves file size (~585→~300 MB) and speeds decode, but quality loss
  is more pronounced on a 0.6B model. **Explicitly declined** for now (quality),
  recorded as an option if size/speed ever dominate.

Ruled out (do not re-propose without a toolchain change):

- **`experimental_use_fp16`** (fp16 KV cache) — fails to convert Qwen3-0.6B on
  litert-torch 0.9.2 (`RuntimeError: expected scalar type torch.float32 but
  found torch.float16`). LiteRT-LM has no int8 KV cache and no runtime
  cache-dtype knob, so on a dense-attention model `cache_length` is the only
  KV-memory lever. (Gemma is cheaper because of sliding-window attention, not a
  cache-dtype trick — a saving that does not transfer to Qwen3.)
- **`split_cache`** — hardcodes the cache back to fp32 and targets GPU/NPU
  dynamic prefill; no memory benefit for us.
- **MTP / speculative decoding** (`assistant_model`, `mtp_verifier_step`) —
  needs an MTP head Qwen3-0.6B doesn't ship, and is GPU-oriented.

Evaluated and NOT adopted:

- **`externalize_embedder`** (mmap the embedding table as its own bundle
  section) — measured on Qwen3-0.6B (emulator): **no** resident-RAM reduction
  (~980 MB after load with or without it), while it **grew the file ~158 MB**
  (585→735 MB) because the separated embedder is stored less compressed. On the
  emulator's slack RAM the mmap'd pages stay fully resident, so PSS is
  unchanged; the real benefit (reclaimable pages under memory pressure) is
  unobservable here and is offset by the larger download. Google relies on it
  for Gemma's ~1.1 GB embedding — a different regime than Qwen3-0.6B's ~156 MB.
  Knob kept (off) in `scripts/model-conversion/` for models where the embedding
  dominates.

## Validation results (2026-07-25)

Resolution of the four items above, as of Task 12 (docs + full verification).
Items 2 and 4 need the Pixel 10 Pro device session and are recorded as
pending, not resolved here.

1. **Plugin Gradle wiring survives `android:init` + shadow-dir sync — RESOLVED, empirically, in the implementation sandbox.** A real `tauri android init` + `sync-android-sources.sh` run showed both plugin projects picked up in the generated `tauri.settings.gradle` (`include ':tauri-plugin-file-downloader'` / `include ':tauri-plugin-local-llm'` with `projectDir` pointing at each plugin's `android/`), and the sync script never collides with that: it is a bare `rsync -av src-tauri/android/ src-tauri/gen/android/` whose source tree contains no root Gradle files at all (its K2-toolchain patching, added later, edits the generated root `build.gradle.kts`/`settings.gradle` directly — a separate, additive mechanism, not a conflict with plugin wiring). Confirmed again by the Task 12 full-verification Android build (see below): both plugin modules compile and dex cleanly alongside the generated + shadow-dir sources.

2. **Mobile-plugin command dispatch with the Activity destroyed — PENDING the user's device session.** Not runnable from this sandbox (no emulator constructs a real Activity-destruction scenario meaningfully, and the underlying mechanism — `applicationContext`-only Kotlin, direct-Rust-dispatch IPC bridge — is the same one `docs/architecture/foreground-service.md` already documents and tests for the existing service). Scenario to run: start the foreground service, `adb shell am kill` the main Activity, confirm `plugin:local-llm|*` / `plugin:file-downloader|*` commands still dispatch from the service WebView.

3. **TPU-optimized Gemma 4 (Pixel 10) artifact — location unconfirmable from this sandbox; catalog ships without it, per the spec's own fallback.** `huggingface.co` was proxy-blocked in every implementation-sandbox session that touched this (Task 4, Task 5, Task 6), so the exact HF repo id/gating state for the flagship TPU-optimized build could not be verified, and per this section's own item-3 language ("if its location can't be confirmed, ship without it") Task 6's catalog (`src/local-llm/catalog.ts` / `AUTHORED_MODELS`) omits it. A test (`CATALOG_REPOS stays in sync with the app catalog`) already asserts `scripts/pin-local-models.mjs`'s `CATALOG_REPOS` and the app catalog stay 1:1, so adding this entry to one without the other fails loudly — revisit both together at pin time, once the artifact's real repo id is known.

   **`litertlm-android`'s minSdk against PiDroid's — RESOLVED (Task 2/4).** `litertlm-android:0.14.0`'s own AAR manifest declares `minSdkVersion 23`; both plugin modules (`src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts`, `src-tauri/plugins/tauri-plugin-local-llm/android/build.gradle.kts`) set `minSdk = 24`, which is `>=` the AAR's floor, so no compatibility gap exists. The local-llm module's `build.gradle.kts` carries a comment recording this reasoning inline.

4. **Prefill/decode throughput per backend on the Pixel 10 Pro — PENDING the user's device session.** No representative-agentic-prompt timing exists yet (long system prompt + tools, per backend). Record NPU/GPU/CPU numbers there to set the default model recommendation.

**Additional device-session findings, evidenced by pushed commits** (not run by this
implementation sandbox, but confirmed from the commits the user's device/emulator
session pushed onto this branch):

- **`6cda9cf`** (`build(android): move to K2 (KGP 2.4.10) so litert-lm generate() works on-device`) — the on-device run reached a real `generate()` call and hit exactly the runtime metadata-skew failure Task 4's report predicted as an escape hatch (`NoSuchMethodError: SendChannel.close$default`, thrown from `Conversation$JniMessageCallbackImpl.onDone`): Kotlin 1.9 + `-Xskip-metadata-version-check` compiles litert-lm 0.14.0 cleanly but cannot supply the coroutines-1.11.0 runtime ABI it calls into at completion time. **The escape hatch was taken, not merely documented**: `scripts/sync-android-sources.sh` now bumps the generated root `build.gradle.kts` to `kotlin-gradle-plugin:2.4.10` and K2-patches the three third-party Gradle modules (`:tauri-android`, `tauri-plugin-deep-link`, `tauri-plugin-opener`) that don't yet build under K2 upstream. This **supersedes** the original "compile-time compatibility settled in-sandbox via `-Xskip-metadata-version-check`, KGP bump is a documented-but-unneeded escape hatch" framing recorded during implementation — the hatch is now the shipped mechanism, and the runsheet/plugin README wording has been updated to match (see `docs/architecture/local-llm.md` and `src-tauri/plugins/tauri-plugin-local-llm/README.md`'s "Toolchain" sections).
- **`280a5f2`** and **`3b5807a`** — device-run-informed test fixes: driving plugin guest-js via an injected esbuild bundle instead of a cross-origin `import()` (Android WebView rejects the latter), and tolerating in-flight pipeline tokens in the `cancelGeneration` assertion (observed real streaming behaviour the original heuristic didn't account for). Both are evidence the device/emulator session actually exercised `tests/android/local-llm.spec.ts` and `tests/android/file-downloader.spec.ts`, not just compiled them.

**Shipped-vs-sketched drifts (recorded 2026-07-25, final whole-branch review).**
Three places where the delivered surface differs from this spec's interface
sketches, none of them behavioural regressions, all recorded here so a future
reader compares against reality rather than the sketch. (a) `listDownloads()`
rows carry **`absolutePath`, not `relativePath`**, and Android only populates it
for *complete* rows (`DownloaderPlugin.kt`'s `cursorToEntry` reads
`COLUMN_LOCAL_URI`, which is meaningless mid-download) — so `absolutePath`
cannot be the reattach key for an in-flight download. The mechanism that
actually survives an app restart is Task 9's `downloadId` → catalog-entry
mapping persisted in `localStorage` by `LocalModelSection.tsx`, with the
`absolutePath`-to-expected-path comparison kept only as a fallback for entries
with no persisted mapping. (b) `loadModel`'s **`visionBackend?` parameter was not
shipped**: it is deferred with multimodal support, which v1 does not have (the
catalog registers text-only models — `input: ["text"]` in
`local-model-provider.ts`), so there is nothing for a second backend selector to
apply to yet. (c) The catalog **ships Gemma 4 E2B only, not E4B** — the E4B
artifact was not pinnable from any implementation sandbox (`huggingface.co`
proxy-blocked, same cause as item 3's TPU-Gemma omission above, which is already
recorded), and `scripts/pin-local-models.mjs`'s `CATALOG_REPOS` sync test means
adding it must happen in both places at pin time.

**Emulator spec status:** both device-dependent specs (`file-downloader.spec.ts`,
`local-llm.spec.ts`) have been exercised in the user's device session, evidenced by
the fix commits above; a formal, full-suite-green confirmation of both specs still
awaits that session's own report. **Catalog pin run** (`npm run pin-local-models`)
is still PENDING a network-capable session (this sandbox's `huggingface.co` block
never lifted across any implementation task).
