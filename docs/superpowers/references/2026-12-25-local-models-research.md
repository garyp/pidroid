# Local (on-device) models: research and recommendations

Date: 2026-12-25. Tickets: `pid-8w56` (this research), `pid-u6m1` (Phase 3 epic). Research only: nothing here was
built, run or measured.

Marks: **[src]** read in source, a model file, a package or a live API response; **[doc]** a project's own docs, issue or model card;
**[web]** search summaries only, the page itself not read; **[inf]** inference, to be checked; **[gdoc]** stated or
confirmed by Google's official docs on developers.google.com (read 2026-12-25).

"Lite LM" is Google's LiteRT-LM, which V1 already uses **[src]** (`litertlm-android:0.14.0`).

## 1. Recommendations

1. **Start from PR #97's design, not V1 main and not Ensu.** Keep its engine trait, one-model slot,
   release-before-load rule, `LlmEvent` wire, catalog with per-variant runtime, llama.cpp chat shim and symbol check.
2. **Engines are core, not an extension or a builtin** (owner decision 35). A `ModelEngine` trait in the Rust core
   (spec §7.5), with two engines behind it, each outside the core's process (item 4):
   - llama.cpp in Rust: `llama-cpp-2` 0.1.161 plus a rewritten `common_chat_*` shim, which keeps arbitrary tool
     schemas and the model's own Jinja template. It goes in its own crate and native library, not linked into
     `pidroid-core`. Build it with the Vulkan backend and CPU fallback (§5, "llama.cpp on the GPU").
   - LiteRT-LM: its official prebuilt **C API**, called from Rust. The v0.21.0 GitHub release ships
     `litert_lm_c_api-1.2.0.zip` with headers and `liblitert-lm.so` for Android arm64 and x86_64: 280 `litert_lm_*`
     symbols under a versioned ABI, including tools, tool choice, message history, thinking config, output limit,
     finish reason, cancel and the NPU dispatch directory **[src]**. No Kotlin host is needed. This keeps spec §7.5's
     order, with a small Kotlin host over the Maven AAR as the fallback (the AAR's own `.so` exports only JNI entry
     points). The C library was inspected, not linked or run. The GPU accelerator is in the `litert-gpu` AAR
     (`libLiteRtClGlAccelerator.so`) **[gdoc]**; whether the C library loads it is for the spike. Google's docs list
     Kotlin and C++ as the stable native APIs and have no C API guide (their v0.21.0 notes only mention it)
     **[gdoc]**, so this route is less supported than the fallback.
3. **The runtime sees local models as one more pi-ai provider**, registered in `runtime-js` core code, whose stream
   is backed by host calls shaped like the existing `fetch_open` / `fetch_read` / `fetch_abort`.
4. **Run the engines outside the app's main process from the start.** Both runtimes can abort the process in ways no
   `try` or `catch_unwind` stops (§3.3). This is earlier than spec §7.5, which starts in-process. In the core,
   `ModelEngine` is a client speaking one bounded message protocol and treating the engine's frames as hostile, as it
   does those of `:runtime` and `:codemode`. The user can load unvetted files, so where each engine runs is part of
   the design, not a later hardening (§7.3, decision J):
   - **llama.cpp's process follows its backend:** on the CPU, an `isolatedProcess` service that gets the model as a
     file descriptor; on the GPU, the ordinary `:engine` process, because an isolated process can't open the GPU.
   - **LiteRT-LM runs in the ordinary `:engine` process, for all files**, on the GPU with a CPU fallback. Only an
     isolated process lacks the GPU **[src]**, so the app's main process is not needed for either engine.
5. **Port V1's download engine**, which is a user-initiated data transfer (UIDT) job with OkHttp, not Android's
   `DownloadManager` (§3.2). Drop the Tauri layer. **The user can download any GGUF or `.litertlm` file from Hugging
   Face** (owner, §2 L): Rust builds the URL from repo, commit and file, and checks the published SHA-256 where there is one
   (§7.2). No Hugging Face token, so no gated repos (decision K). **A file the user picks is treated like a recommended
   one** (decision O): what nothing has checked is said before they choose, not forbidden.
6. **GPU on both engines; NPU later.** LiteRT-LM uses the GPU by default, with a CPU fallback. A third party ran it on
   the Pixel 11 Pro XL's GPU: the first token came sooner than on the CPU, but generation was slower (§4a). llama.cpp
   ships the Vulkan backend but starts on the **CPU**, with the GPU as an experimental per-model switch, until a GPU and
   driver have been checked. On the owner's PowerVR GPU the latest reports are wrong output, firmware crashes and
   generation about four times slower than on the CPU (§5), and llamadart refuses llama.cpp's Vulkan on that GPU
   (§4a). NPU support is still to be built, after GPU (§2).
7. **Recommended models**, a list shipped with the app next to the free choice (details and evidence in §5, "Models"):
   - **Gemma 4 E2B**, the first model, on both runtimes.
   - **MiniCPM5-2B** (new in this revision), the small llama.cpp model, in place of Qwen3.5 2B.
   - **Qwen3.5 4B** on llama.cpp, in its MTP build.
   - **Gemma 4 E4B** once the memory spike confirms it.
   - Next, when a `llama-cpp-2` release carries a newer llama.cpp: **LFM3-1.7B** and **Nanbeige4.3-3B**.
   - For the agent's 8K+ context, the only LiteRT-LM files found that qualify are Google's Gemma 4 ones; the other
     conversions read are built for 4096 tokens. Everything else is a llama.cpp model.
   - Pin every recommended file to a Hugging Face commit, size and SHA-256. "Recommended" may only be shown once the
     file has passed the tool-call bar on the phone (§9).
8. **First version takes text only, shaped so that image input is a small follow-up** (§7.1).
9. **Multi-token prediction (MTP) is in the first version** (§5, "MTP"): the Gemma 4 files and the Qwen3.5 MTP build
   carry or pair with a drafter on both runtimes. MiniCPM5-2B has none and runs without it. Supporting it is not the
   same as turning it on: on Pixel CPUs a third party measured it slower (§5, "MTP").
10. **Decision models** (owner: "nice to support", so desired, not required): local pi-ai `classifier` models on both
    engines. They are the first follow-up after chat (§2 P), and the first version's protocol and records leave room
    for them (§7.4).

## 2. Decisions

Owner decisions (2026-12-25):

| # | Question | Decision |
|---|----------|----------|
| A | Tensor NPU support in public releases | **Build it in**, public releases included. While the licensing question ([LiteRT #13409](https://github.com/google-ai-edge/LiteRT/issues/13409), §6) is unresolved, it can sit behind a disclaimer to users. |
| C | Engine process | **A separate `:engine` process from the start**, which changes spec §7.5's in-process first. |
| D | New dependencies | **Approved:** adding the LiteRT-LM and llama.cpp libraries. That covers LiteRT-LM's C API release zip (pinned by hash), the `litert` GPU and Tensor NPU runtime libraries from Google Maven, and the `llama-cpp-2` crate. If the Kotlin fallback is needed, `litertlm-android` pulls in `litert-gpu`, `litert-ynnpack`, gson, kotlin-reflect and coroutines. OkHttp is a de facto standard and needs no approval. |
| F | Phone | Pixel 11 Pro XL with **16 GB** of RAM. |
| G | Vision and audio | **Text only** in the first version, designed so that image input is easy to add as a follow-up (§7.1). Audio stays deferred. |
| M | Speculative decoding (MTP) | **Required in the first version.** Verbatim: "Also I forgot to mention that we should support MTP, as the v1 PR branch did (from what I remember)." What V1 did is in §3.5. |
| K | Gated and token-only Hugging Face models | **Left out.** Verbatim: "It's fine to leave out gated HF models." No Hugging Face token in the first version (§7.2). |
| H | Blocked sites | The owner added `developers.google.com` to the allow list, and said search summaries are fine for the phone's device specs, so spec sites are not needed. |
| I | NPU risks and order of accelerators | The licensing risk and the NPU's 4096-token limit (Google's docs list 8192, §6) are accepted ("that's fine"). "We can start with GPU" is **read** as: GPU is the first accelerator and NPU support follows later; it is still to be built (A). If the owner meant something else, say so. |
| O | Trusting the user (OD-36) | Verbatim: "As a general principle, the user should be trusted. So, for example, a user-selected model shouldn't be locked down more than a pre-screened model that ships with the app. As long as the user has the necessary information to make an informed decision, their choices are as trusted as the app's default choices." Applied in §7.2 and §7.3: a picked file gets the same settings and choices as a recommended one; limits that remain are technical. |
| N | A picked GGUF on the GPU, outside the isolated process | **Follows from O:** the same per-model CPU/GPU switch for picked and recommended files (§7.3). |
| P | Decision models: first version or follow-up? | **Follow-up**, the first one after local chat. Verbatim: "Follow up is fine" (§7.4). |
| J | Which process each engine runs in | **GPU support is required, on llama.cpp too if it can have it; losing isolation for GPU is accepted.** LiteRT-LM runs in the ordinary `:engine` process for all files; llama.cpp follows its backend (§7.3). Verbatim: "Why would a separate process not allow running on the GPU? We definitely need to support GPU. If that can only run in the main process, then let's accept that limitation. Also, my understanding is that LiteRT LM models are a bit safer than GGUF models in that sense, so maybe only the latter require a separate process." A separate process can use the GPU (only an isolated one can't), so the main process is not needed. Later: "Why would llama.cpp only support CPU? Does it not support GPU on Android?" It does (§5). What running user-picked files unisolated exposes is in §7.3. |
| L | Which models can be downloaded | **Any model on Hugging Face.** Verbatim: "For downloads: I should be able to download any model from hugging face. There's no security concern because downloads are only initiated by the user." Turning the catalog into a list of recommended models, and the limits and checks in §7.2 and §7.3 (formats and files an engine loads, trusted-UI start, hash check, Hugging Face hosts, isolation), are this report's design recommendations, within decision O, not part of this one. |

Owner request (2026-12-25), after the decisions above: "llamadart does seem like it could be a useful source of
inspiration for how to best implement things on mobile. It has experimental support for Vulkan on Android for
llama.cpp, so maybe we could do GPU after all. Also, it'd be nice to support decision models via both ML engines too."
The first part is answered in §4a, the second in §7.4.

Still open (recommendations the owner has not ruled on):

| # | Question | Recommendation |
|---|----------|----------------|
| B | "DownloadManager integration": the system `DownloadManager`, or V1's final UIDT engine? | UIDT. V1 replaced `DownloadManager` for resume, metered-network and notification reasons. Work proceeds on this unless the owner says otherwise. |
| E | Copy code from Ensu? | No. It is AGPL-3.0 and this repo has no license file. Borrow ideas only. |
| Q | Google's MediaPipe Decision Maker library, for LiteRT decision models LiteRT-LM can't run? | Not now. It is a new dependency, so ask when the follow-up is planned (§7.4). |

The NPU disclaimer's wording is legal copy, so it needs the owner's approval (CLAUDE.md, "Copy and error messages").

## 3. V1

### 3.1 What exists

- **V1 main** has the merged LiteRT-LM support (PRs #79-#106). NPU was verified on a Pixel 10 Pro (Tensor G5) with
  Gemma 4 E2B (#105) **[doc]**.
- **[PR #97](https://github.com/garyp/pidroid/pull/97)**, open, `claude/local-llm-llama-cpp-2f5ksi@8356e4af`
  (+21764/-742, 85 files), adds llama.cpp: `LocalLlmEngine` trait, `llama-cpp-2 =0.1.153`, a hand-written C++ shim,
  four GGUF models, desktop end-to-end tests. No review comments. Validated on an x86_64 emulator only (102/102 Android
  tests; shim symbol check 1379 defined, 0 undefined); **never on a real phone** **[doc]**.
- `claude/local-llm-llama-cpp` is an earlier partial attempt; ignore it.
- `docs/architecture/local-llm.md` (on the PR branch) is the best single description; parts are stale **[src]**.

Code, under `src-tauri/plugins/tauri-plugin-local-llm/` on the PR branch **[src]**:

| Piece | Verdict |
|-------|---------|
| `src/engine.rs` (trait, one-engine slot, release before load) | Port, as the core's `ModelEngine` |
| `src/llama/{model,context,generate,stream_decode}.rs` | Port, against 0.1.161 |
| `shim/chat_shim.{cpp,h}`, `llama/chat_shim.rs`, `scripts/check-llama-shim-symbols.sh` | Keep the approach; rewrite the shim against current `common/chat.h` |
| `LiteRtLmEngineHost.kt` (81 KB) | Replace with Rust over the C API; keep it as the reference for prefix-delta and tool-call handling |
| `src/local-llm/catalog-data.json`, `select-variant.ts`, `scripts/pin-local-models.mjs` | Keep the shape for the recommended list and the GGUF sibling filtering; fix SoC matching (below) |
| `src/agent/local-llm/{event-adapter,request-mapping,response-text-scanner}` | Reference only; replaced by the pi-ai provider |
| `scripts/fetch-npu-runtime.sh` | Drop |

**Variant selection bug to fix:** `selectArtifact` hands a vendor's only variant to any device of that vendor, so a
Tensor G5 build is offered to every Google phone, including the G6 Pixel 11. V1 has no automatic fallback from a
build that fails to load, and NPU failures can abort the process. Match the exact SoC, and otherwise use the generic artifact **[src]**.

### 3.2 The download plugin

`src-tauri/plugins/tauri-plugin-file-downloader/` **[src]**. Its final form (on V1 main and PR #97) **does not use
`DownloadManager`**: V1 `docs/superpowers/specs/2026-08-06-uidt-download-engine-design.md` replaced it because
`DownloadManager`'s bookkeeping was insufficient, it could not truly resume when the user forced a download over a
metered network, and its notification could not be customised. The earlier `DownloadManager` code is only in history
(`7574b457`, `5eff30f0`).

- **Reuse as a plain Android library:** `DownloadEngine.kt` (2279 lines: OkHttp, `Range`/`If-Range` resume, orphan
  sweep, reboot reconcile), `DownloadUidtJobService.kt`, `DownloadEngineBindService.kt`, `DownloadRequestStore.kt`,
  `DownloadActionReceiver.kt` (pause, resume, cancel), `RangeResume.kt`, `Classification.kt`,
  `NotificationFormatting.kt`, and the JUnit/Robolectric tests. It runs in its own `:downloader` process.
  Check `DownloadEngineBindService` against the conditions below.
- **Drop:** `DownloaderPlugin.kt` (Tauri glue) and the Rust plugin layer; keep the logic of `paths.rs` (staged file,
  verify, then atomic swap when the recommended list re-pins a model).
- **Change:** store under `filesDir/models`, excluded from backup and from the agent's file system (V1 used external
  storage only because `DownloadManager` could not write internal storage **[inf]**). Verify SHA-256 *before* moving
  the file into place (V1 moved first). "Ready" means the file matches the recorded hash, never that a download record
  says so (the lesson of `claude/qwen3-download-state-bug-t47ajn`).
- `claude/download-manager-notification-tap-hk3zq3` and `...-t47ajn` fix the old plugin only.

The v2 tree has **no downloader yet**, although spec §6 and §7.1 speak of "the existing downloader" **[src]**. A Kotlin
downloader makes its own network calls, outside Rust egress. That is acceptable for a trusted Kotlin adapter, which the
spec already plans, on these conditions:

- Only the trusted UI starts a download (§7.2). Rust turns (repo, commit, file) into the URL and hands the downloader
  that URL, the size and the SHA-256, so an edit to the JavaScript can't start one or change any of them.
- HTTPS only; **every redirect hop** must be `huggingface.co` or a subdomain of `hf.co`; no credentials; a free-space
  check first. V1's client is a default `OkHttpClient` with longer timeouts, which follows redirects to any host
  **[src]**, so this check is new code.
- A resume starts again from the `huggingface.co` resolve URL: the CDN URL it redirects to is signed and expires after
  an hour **[src]**, so it is never stored.
- Rust checks the SHA-256 and owns "ready".
- The service is not exported, and the downloader never opens the core's databases.

PR #97 already had a Hugging Face token (one `requiresHfToken` catalog entry, a token row in the UI), sent as an
`Authorization` header that `DownloadRequestStore` keeps in `SharedPreferences` **[src]**. Don't port that part.

### 3.3 Workarounds: still needed?

| V1 workaround | Today | Evidence |
|---------------|-------|----------|
| NPU dispatch `.so` fetched from a GitHub release, trust-on-first-use hash | **Drop** | Maven `com.google.ai.edge.litert:litert-npu-runtime-google-tensor` 2.5.0 ships `libLiteRtDispatch_GoogleTensor.so` and the compiler plugin, arm64 **[src]** |
| Hand-written `<uses-native-library libedgetpu_litert.so>` | **Mostly drop** | That AAR's manifest declares it and `libedgetpu_util.so` **[src]**. `libOpenCL.so` and `libvndksupport.so` (`required="false"`) are still yours **[gdoc]** |
| `useLegacyPackaging = true` | **Probably keep** | `Backend.NPU(nativeLibraryDir)` and llama.cpp dynamic backends both load from a directory; Ensu sets it **[inf]**. Google's NPU guide calls for it for Qualcomm's libraries **[gdoc]** |
| Kotlin/KGP patching, `-Xskip-metadata`, coroutine overrides | **Drop** | No Tauri; app is on Kotlin 2.4.21 and litertlm 0.21.0 declares current dependencies **[src]** |
| `maxTokens` ignored | **Drop** | `ConversationConfig.maxOutputToken`, a finish reason and executor stats exist **[src]** |
| `enable_thinking` passed twice via `extraContext` | **Drop** | `ThinkingConfig(enableThinking, thinkingTokenBudget)`; the C API has the same **[src]** |
| Global speculative-decoding flag and capability probe | **Replace** | `speculativeDecodingConfig` (off, on, adaptive) per engine and session; the global flag is deprecated **[src]**, though Gallery and Google's Android guide still use it. MTP is required (§5, "MTP") |
| Constrained-decoding flag | **Re-test** | Flag still exists; 0.21.0 uses LLGuidance for tool calls by default **[doc]** |
| Prefix-delta tracking and rebuild on "rendered template string does not start with previous" | **Keep a fallback** | The check is still in `runtime/conversation/conversation.cc`. `filterChannelContentFromKvCache` may remove one trigger **[src]**/**[inf]** |
| Scanning replies for inline `<think>` and stray end tokens | **Drop if** only full-template artifacts ship | **[inf]** |
| Own `gbpeck` conversion of Qwen3 to keep Jinja | **Probably drop** | `litert-community` now publishes Qwen3 and Qwen3.5 conversions; their templates were not checked |
| Synthesised tool-call ids | **Keep** | Kotlin `ToolCall` has only name and arguments **[src]**; check what the C API's JSON returns |
| llama.cpp: own shim instead of `llama-cpp-2` tool FFI | **Keep** | `llama-cpp-rs` HEAD exposes no chat or tool parsing **[src]**. The shim's parser signatures are outdated **[inf]** |
| `build.rs` finding vendored headers by registry path | **Probably keep** | 0.1.161 exposes no header directory **[inf]** |
| `llama-cpp-2 =0.1.153` pin | **Update** | 0.1.161 (2026-11-03), vendoring llama.cpp `d812350` (v0.6.0, b11429) **[src]** |
| llama.cpp constrained decoding off (grammar `GGML_ASSERT` abort) | **Risk remains** | `src/llama-grammar.cpp` at `d812350` still has `GGML_ASSERT`/`GGML_ABORT` and now throws `std::runtime_error`; `LlamaSampler::sample` has no C++ catch **[src]**, so either can kill the process **[inf]** |
| Android NDK and API-level skew, `libc++_shared` | **Mostly drop** | `build.rs` reads the standard NDK and API-level variables; app `minSdk` is 36 **[src]**. New `dynamic-backends` feature builds per-CPU variants |
| No prefix reuse for Qwen3.5 (recurrent state, thinking dropped on replay) | **Now solvable** | State checkpoints, as Ensu does (§4) |

Keep these lessons: release the old model before loading the next (memory); an 8K context at least (2048 overflowed on
the agent prompt); surface turn errors rather than an empty reply; verbose native logging was what diagnosed the NPU;
don't accept a sampled token twice; `n_rs_seq` must not be 0 for recurrent models.

### 3.4 Old sessions

Only partly read: the earliest part reached of the evaluation session and a few late pages of the build session.

- `session_0195P8RvYWSwzEiWVeVY5Hh7` built PR #97; the pages read were mostly CI work. The PR body and
  `local-llm.md` record its results: the armed grammar ran on the emulator without aborting, but the llama.cpp default
  stays off until real-device, sampled, multi-model testing; MTP and desktop support have follow-up plans.
- `session_01Pb8yX7Bev26kJaoKniWTXt` (llama.cpp design):
  - The owner asked for mostly the same models as on LiteRT-LM, with Qwen3 swapped for Qwen3.5 or 3.6 of similar
    size.
  - V1 scoped llama.cpp to text only, single-file quants and no speculative decoding.
  - Tool-call parsing is inferred from each model's Jinja template, which publishers change: pin GGUFs by revision.
  - Qwen3.5 GGUFs can bundle MTP weights (Gemma 4's drafter is a separate model).
  - Google's `wNa8o8` mobile quants are LiteRT-LM only; llguidance could enforce JSON Schema directly.
- `session_01QEBdpXi3yo54gdsdfuha3t` (NPU): two native libraries were needed. Left open: gating of the "auto" backend,
  because a native abort defeats the NPU to GPU to CPU fallback.

### 3.5 What V1 did about MTP

| | V1 `main` (to #106, `af039c4e`) | PR #97 branch (`8356e4af`) |
|---|---|---|
| LiteRT-LM | A setting, Auto / On / Off (#93), default Auto, and a capability probe **[src]** | The same, inherited from `main` **[src]** |
| llama.cpp | Not present | **MTP not implemented**: `LlamaCppEngine::load` ignores the setting **[src]** |

- **Auto was in effect off.** It left LiteRT-LM's flag unset. In v0.14.0 the JNI layer then sets nothing and the
  executor's `enable_speculative_decoding` defaults to false, so no drafter is created **[src]**. V1's comments say
  "use the model's default", which is the Kotlin API's wording. Only **On** enabled MTP. No record of it running on a
  device was found; its end-to-end test uses a mock **[src]**/**[inf]**.
- **The llama.cpp part that did land** is that the two Qwen3.5 catalog rows were swapped to the MTP-bundled GGUFs, so
  the weights would already be on the phone, unused. The plan
  `docs/superpowers/plans/2026-08-02-local-llm-mtp-speculative-decoding.md` (on that branch) was never carried out
  beyond that swap **[doc]**. Its analysis (two contexts over one model for Qwen3.5, a separate drafter for Gemma 4,
  `n_rs_seq` derived from the draft length) is still the shape to follow.

## 4. Ensu today

`ente-io/ente@2796c2d3` (2026-12-25), **AGPL-3.0** **[src]**. Code: `android/apps/ensu`, `rust/crates/ensu`,
`rust/crates/assets`.

- **Runtimes:** llama.cpp only (`llama-cpp-2 =0.1.158`, with `mtmd`), **CPU only on Android** (`nGpuLayers = 0`, mmap).
  Metal on Apple, Vulkan on Linux. No LiteRT-LM.
- **Build:** `dynamic-backends` on arm64 with `armv8.0_1`, `armv8.2_1`, `armv8.2_2`, `armv8.6_1` only (no armv9 or SME),
  16 KB alignment check, `useLegacyPackaging`. A build-script TODO says `llama-cpp-sys-2` panics under Cargo 1.100's
  new build layout and sets `__CARGO_TEMPORARY_BUILD_DIR_NEW_LAYOUT_OPT_OUT=1`; expect to hit this.
- **Models** (Ente's own Hugging Face repos, revision and SHA-256 pinned): more than 8 GiB RAM gets Gemma 4 E2B
  Q4_K_M (3.1 GB plus 1 GB projector); more than 4 GiB gets LFM2.5-VL-1.6B; else LFM2.5-350M. Also Qwen3.5 0.8B, 2B,
  4B and Gemma 4 E4B (desktop). Phones offer no choice. Default context about 12000.
- **Tool calling:** templates recognised by hash and rendered by hand-written code per family (LFM, Gemma, Qwen), with
  hand-built GBNF; unknown templates get no tools. Built for a few fixed tools, so it does not cover PiDroid's
  arbitrary tool schemas **[inf]**.
- **Downloads:** a thin UIDT job for keep-alive and notification; the transfer is in Rust (ranged, parallel, SHA-256).
- **Ideas worth borrowing:**
  - State checkpoints in the prompt cache (turn start, turn end, divergence; 128 MiB budget), so hybrid models can
    rewind.
  - Memory budgets per operation, and model eviction on memory pressure with a cooldown.
  - One worker thread per context with `catch_unwind`; fewer generation threads in the background, read from the
    process's allowed CPU list.
- Since the earlier report (`docs/egm-review/context/research-llamacpp-rationale-and-ensu.md`): still CPU only and
  hand-written per family; it now has checkpoints, To Do tools, summaries for long chats, notes and voice.

## 4a. llamadart: mobile practice

[`leehack/llamadart`](https://github.com/leehack/llamadart) `@ef84025` (2026-12-25, 0.37.0), a Dart and Flutter library
over llama.cpp, LiteRT-LM and stable-diffusion, **MIT**, so code can be copied with attribution. Read, not run. Its
native builds are in `llamadart-native` (`@69f666f`) and `litert-lm-native`, both MIT.

### Android Vulkan **[src]**

- Upstream llama.cpp (v1.2.0, a submodule, not a fork) with `GGML_VULKAN=ON`, `GGML_BACKEND_DL=ON` (backends as
  separate libraries), pinned Vulkan-Headers, `android-28`, and patches carried as files. The one for Android Vulkan
  turns integer-dot-product pipelines off on every Android GPU (patch 0013, an Adreno bug).
- **On Android, `auto` means CPU.** Vulkan is used only on request (`ComputeDevice.gpu` or a Vulkan preference).
- A probe reads each Vulkan device's vendor and name. Vendor `0x5143` with an `Adreno (TM)` name (Qualcomm's driver) and
  vendor `0x1010` with a `PowerVR` name (Imagination's) are **refused**: `gpu` throws, `auto` falls back to CPU with a
  warning. A driver below Vulkan 1.2 is refused too.
- No setting overrides the refusal of these two drivers **[src]** (`resolveVulkanLoadDecision`). The only way past it is
  another backend (OpenCL), which rejects PowerVR. We would not copy that: here it is a CPU default and a warning (table
  below).

**So it does not enable llama.cpp's GPU on a Pixel 11 Pro XL.** llama.cpp's OpenCL backend does not accept PowerVR
either (§5). [PR #2434](https://github.com/leehack/llamadart/pull/2434) is the 0.23.x backport of
[#2384](https://github.com/leehack/llamadart/pull/2384), which added the refusal; nothing up to `@ef84025` lifts it. Its
evidence is a Pixel 11 on native `v1.0.0-3`: garbage from Qwen3.5 and an abort loading Gemma 4 E2B; disabling
cooperative matrix and integer dot product restored Qwen3.5 **[doc]**. No later PowerVR run is recorded.

Its other Tensor measurements **[doc]** (`website/docs/platforms/known-platform-issues.md`): on a Pixel 9 Pro
(Mali) Vulkan generated 2.42 tokens/s against 18.87 on the CPU, and embeddings on a Pixel 8a were far slower on Vulkan.

### LiteRT-LM on the GPU **[doc]**

It runs LiteRT-LM through the C API on Android, which supports the route in §1 (from Dart FFI, with their own
packaging). On Pixel 11, 11 Pro and 11 Pro XL, Gemma 4 E2B (the plain file) ran on the GPU through OpenCL with
`v0.20.0` (`website/docs/guides/performance-tuning.md`). On the Pro XL, warm, one short prompt:

| | CPU | GPU |
|---|---|---|
| Time to first token | 0.505 s | 0.334 s |
| Generation | 27.7 tokens/s | 15.5 tokens/s |
| Engine creation, empty / warm cache | 4.0 / 0.6 s | 27.9 / 3.5 s |

Neither the correctness of the output nor where each operator ran was checked. Long prompts, which the agent has, were
not measured.

### What to adopt

| Practice in llamadart | Here |
|---|---|
| Refuses known-bad GPU drivers **[src]** | Adopt the detection (vendor id and name) for the **default** and for the warning, not the refusal: decision O keeps the user's switch. Default CPU on any unchecked driver |
| Qwen3.5-0.8B int8 on LiteRT-LM GPU aborted on a Pixel 9 Pro, so that exact file is refused there **[doc]** | A known-bad list per file, chip and backend that sets the default and the warning |
| Writes a marker before NPU engine creation, keyed by model, dispatcher, SoC and firmware; a marker left behind means the process died, and the next try is refused unless asked for **[src]**/**[doc]** | Adopt the marker for every GPU and NPU load: it is how §7.3's "remember the crash" survives a kill or reboot. It stops automatic retries only; the user can try again after a warning (decision O). Key it on the driver and firmware too, so an OS update retries |
| LiteRT-LM GPU program and weight caches: one creation at a time per model, size-bounded pruning **[src]** | Give each model a `cacheDir` under `noBackupFilesDir` or `cacheDir`, delete it with the model, and bound it |
| With no thread pool attached, ggml made new workers for every graph on Tensor G6 and generation fell to about 4 tokens/s; a persistent pool per context restored about 55 **[doc]** ([llamadart-native#251](https://github.com/leehack/llamadart-native/pull/251)) | **Must do.** Attach a `ggml_threadpool` per context (`llama_attach_threadpool`; `llama-cpp-2` 0.1.161 has no wrapper, the sys crate binds `llama.h`, which includes `ggml-cpu.h`). Android builds have OpenMP off **[src]** |
| Default 4 threads, never more than the available cores, because ggml's barrier spins **[src]** | Start there; the spike tunes it |
| KleidiAI SME off by default on Tensor G6 (patch 0015) **[doc]** | Leave `llama-cpp-sys-2`'s build without KleidiAI, or set `GGML_KLEIDIAI_SME=0` on G6 |
| Seven Android CPU variants, up to armv9.2 **[src]** | Better coverage than Ensu's four; the spike compares (§9) |
| Loads a GGUF from a file descriptor in a wrapper function **[src]** | Same need as the isolated engine (§7.3); confirms it is practical |
| Tensor NPU: dispatch library extracted (`useLegacyPackaging`), model in internal storage (failed from app-scoped external storage), participation confirmed rather than assumed **[doc]** | Adopt with the NPU ticket. Its G5 table has firmware crashes and graph-version refusals, so exact-SoC matching is not enough: check the firmware too |
| MTP off by default **[doc]** | See §5, "MTP" |
| Constrained tool calls on LiteRT-LM only when a probe of model and tools passes **[doc]** | Same when constraints are tried |

**Nothing to take** for memory sizing (its GPU memory fit is Linux and Windows only), thermal throttling or Android
background and low-memory handling: none was found in `lib/` or the packages **[src]**. Those stay ours. Its chat
templates are its own Dart engine; keep the `common_chat_*` shim.

## 5. Runtimes, Gallery and models today

### LiteRT-LM (v0.21.0, Apache-2.0)

- Android backends: CPU, GPU, NPU **[gdoc]** (LiteRT's GPU backend on Android is OpenCL and OpenGL; NPU vendors include
  Google Tensor G5 and G6, Qualcomm and MediaTek) **[gdoc]**.
- API status: Kotlin and C++ are listed as stable; no C API guide **[gdoc]**.
- Kotlin API **[src]**: `Engine`/`Conversation`, `sendMessageStream`, `initialMessages` for history replay, manual
  tool calling, `maxNumTokens`, `prefillPrefaceOnInit`, `Conversation.clone()`, LoRA, embeddings. The C API (§1) covers
  conversations, tools, thinking, clone, LoRA, embeddings and speculative decoding.
- Dedicated processors for Gemma 3, Gemma 4, LFM2, MiniCPM5, MiniCPM-V, Qwen2.5/3, Qwen4, FastVLM and FunctionGemma,
  and a generic one driven by the file's own tool-call settings; any other model type is refused **[src]**.
- **What a file says about itself** **[src]**: the C API's `c/model_info.h` reports function calling, thinking, input
  types, backends per type, NPU brand and SoC, context size and whether the context is configurable.
  "Function calling" is false when the exporter did not set it, so false means "not declared". It reads a **path**
  only (`litert_lm_loaded_file_create`).
- **Decision engine** (experimental): `c/decision_engine.h` answers typed questions by scoring option labels with any
  chat model, without decoding, and can share a loaded engine. The 0.21.0 release library exports its 32 functions
  **[src]** (§7.4).
- 0.21.0: Qwen4, LLGuidance by default for tool calls, experimental YNNPACK CPU backend, streaming deadlock and
  timeout fixes **[doc]**/**[gdoc]**.
- Google's [Android guide](https://developers.google.com/edge/litert-lm/android) practices **[gdoc]**, to follow in
  either API:
  - initialise off the main thread (it can take 10 s), set a writable `cacheDir` for faster later loads, and close
    conversations and the engine;
  - `automaticToolCalling = false` to run tools yourself, with OpenAPI-style JSON tool descriptions; a tool response
    is matched by tool name;
  - `ThinkingConfig` (with a token budget) and `maxOutputToken` per conversation, and reasoning arrives in the
    `thought` channel;
  - with the Kotlin AAR, `litertlm-android` 0.21.0 brings `litert-ynnpack` and `litert-gpu`; don't also depend on plain
    `litert`;
  - in the low-level `Session` API, don't reuse a session after cancelling it (clone first).
- Official [Gemma 4 E2B](https://huggingface.co/litert-community/gemma-4-E2B-it-litert-lm) (`@c6a1202a`, 2026-12-17,
  Apache-2.0) **[doc]**:

| Artifact | Bytes |
|----------|-------|
| `gemma-4-E2B-it.litertlm` (GPU and CPU) | 2,481,831,936 |
| `..-gpu.litertlm` (web build, see below) | 2,386,877,044 |
| `.._Google_Tensor_G6.litertlm` | 3,453,960,202 |

  **Use the plain file for both GPU and CPU**, so the CPU fallback needs no second download. Both the E2B and E4B cards
  call their `-gpu` file a web build **[doc]**, and Google's Gallery app runs its GPU backend from the plain file
  **[src]**. The card gives up to 32k context for CPU and GPU, and notes that Gemini Nano through AICore is Google's recommended
  production path on supported devices. E4B (3.49 GB; GPU 3.36 GB) has **no official Tensor build**; a
  [community one](https://huggingface.co/litert-community/Gemma4-E4B-IT-Tensor-NPU) reports running on a
  Pixel 11 Pro XL at 4096 context **[doc]**.
- **E4B on 16 GB:** expected to fit **[inf]**. The model cards' CPU memory on an S26 Ultra, at 2048 context and without
  speculative decoding, is 3283 MB on CPU for E4B (E2B: 1733 MB) and 710 MB on GPU (E2B: 676 MB), a figure that
  probably omits GPU allocations **[doc]**/**[inf]**. The recommended llama.cpp E4B file (Google's QAT GGUF) is 5.15 GB before its KV
  cache **[web]** (Hub API); PR #97's is 4.2 GB **[src]**. None of this covers an 8K or larger context, image input or Android's memory limiter, so spec spike 3.2
  still decides: offer E4B only if the limit leaves at least 1.5 GB above its peak.

### llama.cpp (HEAD `5090ef2`; latest tag v1.2.0; MIT)

- `common_chat_*` takes tools, tool choice, thinking, JSON schema and grammar, and returns a lazy grammar with
  triggers and a parser; Gemma 4 and Qwen3.5 are supported **[src]**. The shim is still the right seam.
- The crate vendors an older release (b11429) than upstream HEAD; a model needing newer support waits for a crate
  release.
- The crate's build (b11429, ggml 0.26.0) lacks [#30106](https://github.com/ggml-org/llama.cpp/pull/30106): on GPUs with
  a subgroup size below 32 other than 8 (Mali among them), Vulkan gives **wrong results** for micro-batches above 32
  tokens **[src]**/**[doc]**. In v1.2.0. Until the crate has it, patch it or cap the micro-batch at 32 on such GPUs.
- CPU: Arm kernels up to SME2 with runtime detection (`docs/android.md`) **[doc]**; KleidiAI is an off-by-default build
  option **[src]**.
- No Tensor TPU backend.

### llama.cpp on the GPU

llama.cpp does run on Android GPUs. The trouble found is specific to PowerVR, which the owner's phone has, so it does
not justify leaving GPU support out.

| Backend | Android GPUs | PowerVR |
|---|---|---|
| Vulkan | Any Vulkan driver (Adreno, Mali, PowerVR, others); quality depends on the driver **[src]**/**[inf]** | Runs, with faults (below) |
| OpenCL | Written for Qualcomm Adreno (A6x partly to A8x, verified list in `docs/backend/OPENCL.md`); also some Intel **[doc]** | **Refuses the device** ("unsupported GPU") **[src]**. A draft PR adds PowerVR ([#29038](https://github.com/ggml-org/llama.cpp/pull/29038)) **[doc]** |
| Hexagon | Qualcomm NPU, not a GPU **[src]** | n/a |

**State on PowerVR and Tensor** (read 2026-12-25):

| Item | What it says |
|---|---|
| [#28502](https://github.com/ggml-org/llama.cpp/issues/28502), Pixel 10 Pro (G5, DXT-48-1536) | Every token was id 0 on GPU, correct on CPU. Fixed for the reporter by setting `GGML_VK_DISABLE_COOPMAT`, `..._COOPMAT2`, `..._COOPMAT2_DECODE_VECTOR` and `..._INTEGER_DOT_PRODUCT` to 1 before backend start; they said the GPU was then faster than the CPU. Closed by the stale bot, no maintainer reply **[doc]** |
| [#28214](https://github.com/ggml-org/llama.cpp/issues/28214), Pixel 11 Pro (G6, CXTP) | GPU firmware crashes that usually reboot the phone, and output that differs between identical runs. Closed by the stale bot **[doc]** |
| [#28341](https://github.com/ggml-org/llama.cpp/pull/28341), merged 2026-09-10 | Fixes shader compile failures on Imagination's driver. In the crate's build **[src]** |
| [#32400](https://github.com/ggml-org/llama.cpp/pull/32400), merged 2026-12-08, by an Imagination engineer | "Initial support for PowerVR": the merged commit adds only the vendor id and a subgroup size of 64 (needed by some flash attention shaders), "runs successfully, though not optimally". In v1.2.0; **not** in `llama-cpp-2` 0.1.161 or the unreleased 0.1.162 **[src]** |
| [#34839](https://github.com/ggml-org/llama.cpp/pull/34839), **open**, 2026-12-15 | Pixel 11 Pro, driver 26.1@6967606, Qwen3.5 2B: gibberish on current upstream. Two driver workarounds (a fence-submit fix and cooperative matrices off) give correct output in its tests; **generation 5.59 tokens/s on GPU against 24.12 on CPU**, no prefill figures. No maintainer review yet **[doc]** |
| [llamadart](https://github.com/leehack/llamadart/pull/2384) (a downstream Dart library, §4a) | Still refuses PowerVR Vulkan on Android at 0.37.0 and uses the CPU. On a Pixel 11, Qwen3.5 gave garbage and Gemma 4 E2B aborted **[doc]**/**[src]** |

- So upstream has merged a first PowerVR step, not a fix for the owner's phone. The env vars are a partial workaround:
  in #34839's tests, turning cooperative matrices off without the fence fix passed 8 of 12 matrix cases, not 12
  **[doc]**. The vars exist in the crate's build **[src]**.
- **What the crate exposes** (0.1.161): features `vulkan`, `opencl` and `dynamic-backends`; `n_gpu_layers`, device
  listing and selection, op and KV offload switches **[src]**. With `dynamic-backends`, Vulkan is a separate library
  loaded from a directory, so a process can start without it.
- **Build cost:** the Android Vulkan build needs Vulkan-Hpp headers (the NDK has only the C headers) through
  `VULKAN_INCLUDE_DIR`, SPIRV-Headers through `SPIRV_HEADERS_DIR`, and a host `glslc` to compile the shaders
  **[src]** (`llama-cpp-sys-2` `build.rs`). That is two pinned header packages more, a longer build and a larger
  native library; neither was measured.
- **Ensu** ships CPU only on Android and Vulkan on Linux (§4); no reason for it was found.

**Recommendation:**

1. Build and ship the Vulkan backend (with `dynamic-backends`), CPU fallback, and a per-model CPU/GPU choice.
2. Default by GPU, the same for recommended and picked files: GPU only where it has been checked, **CPU everywhere
   else**. Today nothing has been checked, so the default is CPU: Imagination and Qualcomm drivers have known faults, and
   Vulkan was far slower than the CPU on Tensor's Mali chips (§4a). Set the four variables on Imagination devices.
3. Don't trust a GPU load that merely succeeds. On first use of a model on a GPU and driver, compare a short greedy
   run against the CPU and fall back to the CPU if they disagree; after a crash, don't retry the GPU on its own
   **[inf]**. In both cases say what happened and let the user turn the GPU on again (decision O). This can't catch
   failures that only appear later.
4. Don't carry an upstream patch yet. Spike first, with llama.cpp's own tools at upstream HEAD with and without
   #34839, on the phone. If it is correct and faster, take the fix through a `[patch]` on `llama-cpp-sys-2` until a
   release has it (the crate has no release with even #32400).

Only the phone can settle: its driver version (#34839 keys on 26.1@6967606), whether output is correct with #32400,
with the variables and with #34839, prefill speed (the agent's long prompts make it matter more than generation),
whether it crashes or reboots at 8K context, and the MTP drafter on GPU.

### MTP (multi-token prediction)

A small drafter proposes several tokens and the model checks them in one pass, so output is unchanged and decoding can
be faster. It is in the first version (decision M).

**LiteRT-LM 0.21.0** **[src]**

- C API: a speculative decoding config with mode off, on or adaptive, set on the engine and overridable per session.
  The default is **off**. **Adaptive** speculates only while it is measured to be faster, and falls back to plain
  decoding if the drafter won't load. Leave `lenience` at 0: above it, output changes.
- Set the mode on the **engine**, so the drafter loads at creation. `litert_lm_loaded_file_has_speculative_decoding_support`
  reports whether a file has one.
- Tool-call constraints apply to drafted tokens too, so constrained turns still speculate (CPU and GPU).
- **NPU** (after GPU): the drafter must load at engine creation, adaptive means always on, and it is skipped whenever a
  constraint or non-greedy sampling is in use. So agent turns there may not speculate at all **[inf]**.
- Gallery offers it as a switch, off by default, loaded through the deprecated global flag, and its allowlist does not
  offer it for agent chat.
- **Files:** the generic Gemma 4 E2B and E4B files at the pinned revisions and the E2B Tensor G6 file contain the
  drafter (`tf_lite_mtp_drafter` section, read in the file headers). No extra download. No drafter is expected in the
  community Qwen and MiniCPM files (not checked).

**llama.cpp** **[src]**

- Both of the crate's build (b11429) and current upstream have `draft-mtp`, for Qwen3.5 (head inside the GGUF) and
  Gemma 4 (separate `gemma4-assistant` drafter GGUF).
- `llama-cpp-2` 0.1.161 has `MtpSpeculative` (draft, process, accept), `new_context_with_ctx_other` for Gemma 4's
  shared-memory drafter, and `with_load_mtp` to leave a bundled head unloaded. Its wrapper is documented for
  same-model MTP; **Gemma 4's separate drafter through it was not run**.
- **Tool-call grammar:** drafts are unconstrained; each position is then sampled with the normal sampler chain,
  which applies the grammar, and the round stops at the first mismatch or end token (as upstream's
  `common_sampler_sample_and_accept_n` does). The grammar never accepts a rejected draft. The grammar abort risk
  (§3.3) is unchanged **[inf]**.
- Qwen3.5 is a hybrid model: the context needs `n_rs_seq` equal to the draft length (default 3), which adds that many
  state snapshots (V1 measured 19 MiB each on 0.8B and 50 MiB on 9B; 4B was not measured). Derive it from the load
  request.
- Works on CPU, so it also works in the isolated process (both files by descriptor).

**Weights and cost**

| Model | Drafter | Extra download | Extra memory |
|---|---|---|---|
| Gemma 4 E2B / E4B, LiteRT-LM | In the file | None | E2B: CPU +50 to +220 MB, GPU about none; E4B: CPU +120 to +320 MB, GPU +150 to +230 MB (vendor's CPU-memory column) **[doc]** |
| Gemma 4 E2B, GGUF | Separate: `unsloth/gemma-4-E2B-it-qat-GGUF@66a399f6` `mtp-gemma-4-E2B-it.gguf` (QAT Q4_0; Google's QAT repo has none) | 59 MB | File plus a small context **[inf]** |
| Gemma 4 E4B, GGUF | Separate: `unsloth/gemma-4-E4B-it-qat-GGUF@8c5a9e4f` `mtp-gemma-4-E4B-it.gguf` | 60 MB | Same **[inf]** |
| Qwen3.5 4B | Bundled: `unsloth/Qwen3.5-4B-MTP-GGUF@86835bf9`, Q4_K_M, 2,834,975,040 bytes (replaces the non-MTP pin) | +94 MB | The head plus the snapshots above |
| MiniCPM5-2B | **None** (no MTP layers in its config) **[src]** | | |

A drafter only fits the model it was made for (E2B's output width is 1536, E4B's 2560) **[doc]** (V1 plan). The Qwen
MTP repo carries a newer chat template, so its tool calling has to be tested again (V1 plan F5) **[doc]**. Pairing
Google's QAT weights with unsloth's drafter needs a check.

**Speed is not a given.** The vendor's S26 Ultra figures for E2B are 51.5 tokens/s on GPU plain and 66 to 92 with
MTP, but 40.7 on CPU plain and 36 to 48 with it, slower on one task **[doc]**. On Pixel CPUs llamadart measured Gemma 4
E2B **slower** with MTP: llama.cpp with three draft tokens fell from 25.1 to 19.1 tokens/s on a Pixel 11 and from 17.2
to 9.6 on a Pixel 11 Pro, and LiteRT-LM CPU was slower on all three phones tried; with three or more draft tokens output
could also differ from plain greedy decoding
([llamadart#2424](https://github.com/leehack/llamadart/issues/2424), as summarised in its performance guide) **[doc]**.
MTP on the GPU of these phones was not measured.

**What the design needs**

- A drafter is one more **file role** in a model (§7.1's list of files with roles), pinned, verified and downloaded
  with the model; recommended entries name it.
- A load parameter `speculative: off | auto`, default auto: LiteRT-LM adaptive; llama.cpp **off on the CPU** and, on the
  GPU, on only once measured to be faster on that phone (llama.cpp has no adaptive mode in the crate's wrapper). A
  per-model On/Off switch for the user.
- The engine reports whether it is active; a drafter that fails to load falls back to plain decoding, never to a
  failed turn.
- The llama.cpp decode loop becomes draft-and-verify, with rollback of both contexts, correct with prefix reuse,
  cancel and token accounting. The fit estimate counts the drafter and snapshots.

### Google AI Edge Gallery

[`google-ai-edge/gallery@8f9a716`](https://github.com/google-ai-edge/gallery) (2026-12-17, v1.0.25), **Apache-2.0**, so
unlike Ensu its code can be copied, with attribution. Read, not run. Paths are under
`Android/src/app/src/main/java/com/google/ai/edge/gallery/`; everything below is **[src]** unless marked.

| Area | What Gallery does |
|------|-------------------|
| Runtime | Kotlin API, `litertlm-android` 0.21.0. One `Engine` per loaded model (`ui/llmchat/LlmChatModelHelper.kt`) |
| Engine config | `modelPath`, `backend`, `visionBackend`, audio on CPU, `maxNumTokens` from a setting (allowlist default 4000, slider up to 32000 for Gemma 4) |
| Conversation | `SamplerConfig` top-k 64, top-p 0.95, temperature 1.0 (**none on NPU**), system instruction, tools, `initialMessages`. A reset is cancel, close, new conversation on the same engine |
| Backends | Allowlist `"gpu,cpu"` for Gemma 4, vision on GPU. The user picks; **no automatic GPU to CPU fallback** |
| GPU setup | `<uses-native-library>` (not required) for `libOpenCL.so`, `libOpenCL-pixel.so`, `libOpenCL-car.so`, `libvndksupport.so`; the GPU libraries arrive through the AAR's dependency on `litert-gpu` 2.5.0 |
| Tools | Kotlin `tool()` providers with automatic tool calling (the default); constrained decoding on for agent chat. Skills are listed by name and loaded with `load_skill`; `run_js` runs in a WebView; a wrong tool name gets an error that says what to call |
| Thinking and streaming | `sendMessageAsync` callbacks; `enable_thinking` in extra context; reasoning in the `thought` channel |
| Images | Sent as TGA bytes |
| Long chats | Engine token count; summarises at 75%, falls back to truncating at 90% down to 50% (`agent/sessions/`) |
| Memory | Only a warning dialog when the phone's RAM is under the model's `minDeviceMemoryInGb` (E2B 8, **E4B 12**) |
| Crashes | No separate inference process, and no crash-loop guard found. Cancel and close are serialised because a race between them "crashes natively" |
| Models | `model_allowlists/1_0_25.json`, fetched from GitHub per app version; pins commit and size, no hash. It pins older Gemma 4 revisions than the current ones |
| Downloads | WorkManager (expedited, foreground), `HttpURLConnection`, `Range` resume, free-space check, stall detection with reconnect; no checksum, no `If-Range` |
| NPU | `Backend.NPU(nativeLibraryDir)`. The 1.0.25 allowlist offers no NPU LLM. Releases ship separate per-chip APKs, including `tensor_g6` **[doc]**; a community card says the plain APK and Play build lack the NPU library |
| Pixel 11 | Detects the chip from Pixel system features and model name, not only `Build.SOC_MODEL`; stores models in `filesDir` on some Pixel 10 and 11 builds to avoid a FUSE problem with large model buffers |

**Adopt:**

- One plain `.litertlm` for GPU and CPU; `libOpenCL-pixel.so` in the manifest; no sampler config on NPU.
- Serialise cancel and close, never close a conversation from its own callback thread, close the engine if creating the
  conversation fails.
- Models in `filesDir` (already recommended, §3.2), now with a second reason.
- Don't rely on `Build.SOC_MODEL` alone for exact-SoC matching (§3.1); check what the owner's phone reports.
- Stall detection and reconnect in the download engine; an unknown-tool error that names `tool_search`.

**Differs, and why:**

- **Kotlin API against the C API from Rust.** Gallery is the best-tested Android path, and the AAR packages the GPU
  libraries for you; its tool, history and thinking features match what the C API offers. The C API keeps the engine
  logic in Rust beside llama.cpp. The recommendation stands (§1), but the case is closer than it looked: the spike
  should treat Gallery's behaviour as the baseline, and fall back to a Kotlin host in `:engine` if the C route needs
  much packaging work on GPU or NPU.
- **Tools run in our runtime**, not in the engine: turn automatic tool calling off. Constrained decoding, which Gallery
  uses for its agent, is worth testing on (LiteRT-LM only).
- **Downloads keep V1's UIDT engine**: it verifies and resumes more strictly than Gallery's.
- **Isolation, fallback and memory policy are ours to build**: Gallery has none to copy.

**A zero-code first check:** on the owner's phone, install Gallery and load Gemma 4 E2B on GPU. That answers the
PowerVR question before any code exists.

### Models

Surveyed 2026-12-25: the Hugging Face listings of Google, Qwen, Meta, Mistral, Microsoft, Liquid, IBM, OpenBMB, NVIDIA,
DeepSeek, Zhipu, Moonshot, Hugging Face, OpenAI and others, trending models and `litert-community` **[web]** (Hub API).

Sizes are downloads, a floor for RAM; nothing was measured here. "Crate" is `llama-cpp-2` 0.1.161 (llama.cpp b11429),
by architecture and parser in its source **[src]**; no model was loaded.

| Model (released) | License | LiteRT-LM file, context | GGUF 4-bit | Crate | Vision |
|---|---|---|---|---|---|
| Gemma 4 E2B (2026-03) | Apache-2.0 | 2.48 GB, **32k**, GPU; Google's | 3.35 GB (Google QAT) | yes | yes, audio |
| Gemma 4 E4B (2026-03) | Apache-2.0 | 3.49 GB, **32k**, GPU; Google's | 5.15 GB (Google QAT) | yes | yes, audio |
| MiniCPM5-2B (2026-09) | Apache-2.0 | 1.55 GB, 4096, GPU; community | 1.56 GB | yes, own parser | no |
| Qwen3.5 2B / 4B (2026-02) | Apache-2.0 | 2.0 / 2.4-2.8 GB, 4096, GPU; community | 1.28 / 2.74 GB | yes | yes |
| LFM3-1.7B (2026-10) | LFM 1.0 (no commercial use at $10M annual revenue or more) | 0.99-1.8 GB, 2048-4096; tool calls not parsed per the card | 1.05 GB | **no** (`lfm3`) | separate VL model |
| Nanbeige4.3-3B (2026-12) | Apache-2.0 | none found | 2.79 GB | **no**: loads but gives wrong output | no |
| Nemotron 3.5 Bolt E2B / E4B (2026-10/11), Gemma 4 post-trains | OpenMDW 1.1 | none found | 4.09 / 6.18 GB | yes (`gemma4`) | E4B has a projector |
| Granite 4.2 3B (2026-08) | Apache-2.0 | 2.20 GB, 4096; community | 2.24 GB | yes | no |

Context lengths of community files come from their model cards **[doc]**; the models themselves take 64K (Bolt) to 512K
(Nanbeige). Gemma 4 E2B and E4B are 128K models.

**Published tool-use scores.** Every row is a vendor's own evaluation; harnesses differ between rows, and none uses
PiDroid's tools. They choose what to test, not what is better.

| Source | Scores |
|---|---|
| [Liquid's LFM3 card](https://huggingface.co/LiquidAI/LFM3-1.7B), one harness, BFCL v4 / τ³ | LFM3-1.7B 71.4 / 68.0; MiniCPM5-2B 62.7 / 69.4; Qwen3.5 4B 55.1 / 66.0; LFM2.5-2.6B 55.9 / 56.8; Gemma 4 E4B 48.3 / 33.5 |
| [Qwen's 2B card](https://huggingface.co/Qwen/Qwen3.5-2B), BFCL-V4 / τ² | Qwen3.5 2B 43.6 / 48.8 |
| [Google's Gemma 4 card](https://huggingface.co/google/gemma-4-E4B-it), τ² | E2B 24.5%, E4B 42.2%, 12B 69.0% |
| [NVIDIA's Bolt cards](https://huggingface.co/nvidia/NVIDIA-Nemotron-3.5-Bolt-E4B-BF16), Q4, BFCL-v3 / τ² | E2B: Bolt 62.3 / 32.8, Gemma 59.7 / 25.4, Qwen3.5 2B 56.4 / 35.9. E4B: Bolt 67.3 / 52.3, Gemma 65.0 / 38.7, Qwen3.5 4B 70.6 / 61.7 |

**Recommended models** (the shipped list; still to be tested on the phone)

| Model | Runtime | Artifact (pin) | Why |
|---|---|---|---|
| Gemma 4 E2B | LiteRT-LM (GPU, CPU) | `litert-community/gemma-4-E2B-it-litert-lm@c6a1202a`, plain file | Only small model with an official 8K+ GPU file; image-ready; NPU build exists. Its own τ² is low, so the tool spike matters |
| Gemma 4 E2B | llama.cpp | `google/gemma-4-E2B-it-qat-q4_0-gguf@675cff42` | Same model on the other runtime |
| MiniCPM5-2B | llama.cpp | `openbmb/MiniCPM5-2B-GGUF@8ad02b78`, Q4_K_M | Replaces Qwen3.5 2B: similar size class, higher published tool scores (different harnesses), supported by the pinned crate's source. Text only |
| Qwen3.5 4B | llama.cpp | `unsloth/Qwen3.5-4B-MTP-GGUF@86835bf9`, Q4_K_M (2.83 GB) | Image-ready; MTP bundled; the strongest E4B-class scores in NVIDIA's table (measured on the base model) |
| Gemma 4 E4B | LiteRT-LM and llama.cpp | `..gemma-4-E4B-it-litert-lm@b36a4801`; `google/..E4B..qat-q4_0-gguf@4b4a2c1d` | After the memory spike |

Gemma 4 GGUF entries also pin their drafter ("MTP" above).

**Watch list.** `llama-cpp-rs` HEAD (`6edb00f`, version 0.1.162, not on crates.io) vendors llama.cpp v1.1.1 (b12977)
**[src]**, which has `lfm3` and is past the b12088 that [Nanbeige4.3 needs](https://huggingface.co/Nanbeige/Nanbeige4.3-3B-GGUF).
Evaluate LFM3-1.7B and Nanbeige4.3-3B (whose card claims large leads among models up to 4B) when it is released; LFM's
revenue clause needs the owner's view. Also worth a place in the tool spike: Nemotron Bolt E2B (same architecture as
Gemma 4 E2B, but a larger file).

**Excluded, and why**

- **Too big for a 16 GB phone's app, or for CPU speed [inf]:** Gemma 4 12B (6.98 GB), Qwen3.5 9B (5.4-5.7 GB; a
  possible later experiment), MiniCPM5-15B-A2.5B (7.6-9.1 GB), Nemotron Bolt E4B (6.18 GB as GGUF).
- **No small current model:** Qwen3.6, 3.8 and 4 start at 27B; Meta's newest (Muse Glimmer) is 30B, and Llama's small
  ones date from 2024; DeepSeek, Zhipu, Moonshot and OpenAI (smallest `gpt-oss-20b`) ship large models.
- **No runtime support yet:** Nemotron Dory2.0 4B needs an unmerged llama.cpp PR
  ([#32766](https://github.com/ggml-org/llama.cpp/pull/32766)); its LiteRT-LM conversion has 4096 context.
- **Superseded or weaker case:** LFM2.5-2.6B (by LFM3), Granite 4.2 3B (scores below those above in its own BFCL v4,
  52.4; different harness), Ministral 3 3B and SmolLM3 (2025; no comparable scores in their cards), Microsoft Aion 2.3B
  (no tool benchmarks found) and FrogNano (a coding-agent fine-tune).
- **Not evaluated further:** Spark-X2.6 1.7B/4B (Apache-2.0, architecture is in the crate; a user discussion linked from
  its card reports empty answers), and smaller sub-1B models such as FunctionGemma.

## 6. Pixel 11 Pro XL

| | | Confidence |
|---|---|---|
| Chip | Google Tensor G6 | **[src]** LiteRT names `TENSOR_G6` "Pixel 11 Series" |
| CPU | 1x 4.1 GHz C1-Ultra, 4x 3.4 GHz C1-Pro, 2x 2.65 GHz C1-Pro | **[web]** GSMArena summary |
| GPU | Imagination IMG CXTP-48-1536 (PowerVR) | **[web]** |
| NPU ("TPU") | Supported by LiteRT for G6 **[gdoc]**; needs Android 16+; system library `/vendor/lib64/libedgetpu_litert.so` | **[src]** |
| RAM | 12 or 16 GB depending on storage; sources disagree on which storage tiers get 16. The owner's has 16 GB (§2 F) | **[web]** |

- **GPU:** LiteRT-LM's GPU path is the better candidate; llama.cpp's Vulkan path has the faults in §5. LiteRT's GPU delegate has handling for
  this GPU family (CXTP, "Tensor G6") **[src]**. Third-party `litert-community` cards report MiniCPM5-2B, LFM3 and
  Qwen3.5 files running on a Pixel 11 Pro's GPU, and also files that fail there (out of memory, or no engine) **[doc]**.
  llamadart ran Gemma 4 E2B text generation on its GPU (§4a; correctness not checked), and one app's report has Gemma 4 failing to create a conversation in
  the vision executor on a Pixel 11 Pro XL
  ([Chompass #2](https://github.com/fitguyfitguy/Chompass/issues/2), cause unconfirmed) **[doc]**. So: verify, per file,
  and keep the CPU fallback.
- **NPU setup** **[gdoc]** ([NPU](https://developers.google.com/edge/litert/next/npu),
  [LLMs on NPU](https://developers.google.com/edge/litert/next/litert_lm_npu),
  [Tensor](https://developers.google.com/edge/litert/next/tensor-sdk)):
  - Tensor G5 and G6 are supported, ahead-of-time compiled models only (no on-device compilation), so each chip needs
    its own model file. The Tensor SDK is in beta, behind a sign-up.
  - Runtime libraries are in Maven `litert-npu-runtime-google-tensor` (since 2.3.0); NPU is arm64 only; the engine
    takes `Backend.NPU(nativeLibraryDir)`.
  - Google documents delivery only through Google Play (per-chip feature modules and AI packs); putting the AAR's
    libraries straight into an APK is V1's and our own route **[inf]**.
  - The pages read name no manifest entry, Android version or distribution terms for Tensor.
- **NPU context:** sources disagree. Google's LLMs-on-NPU page lists Gemma 4 E2B for Tensor G6 with **8192** context
  **[gdoc]**. But the published `gemma-4-E2B-it_Google_Tensor_G6.litertlm` (`@c6a1202a`) has graph signatures for 640,
  1024, 1536 and 4096 only in its first 2 MB **[src]**, which suggests 4096 **[inf]**, and the page's 2642 MB size does
  not match that file's 3454 MB, so the table may be stale or describe another build. Settle it on the phone. V1 needed
  about 8K for the agent prompt. The context is fixed at compilation. The design therefore needs:
  - a context limit per recommended artifact, which prompt assembly and compaction follow;
  - if the limit is 4096, either a reduced profile for the NPU artifact (short system prompt, few visible tools, early
    compaction) or a build with more context. Whether one can be compiled from the repo's `_NPU_Uncompiled` file was not
    checked;
  - a CPU or GPU fallback, which is a different file (2.5 GB beside the NPU's 3.45 GB), so the generic artifact must
    be downloaded too for the fallback to work offline.
- **NPU terms:** the runtime AAR is tagged Apache-2.0, but LiteRT's
  [Tensor SDK terms](https://github.com/google-ai-edge/LiteRT/blob/main/litert/vendors/google_tensor/TERMS_OF_USE.md)
  forbid distributing software made with the SDK without Google's written authorisation (4.16), and benchmarking or
  publishing Tensor performance (4.17, 4.18). Whether this covers an app shipping the AAR is the open question in
  #13409 (Google replied 2026-12-21 that it will investigate). The owner decided to ship NPU support regardless, with a
  disclaimer while this is open (§2 A); the disclaimer informs users and does not change the terms. Record no Tensor
  benchmark numbers in the repo (4.17, 4.18).
- **Benchmarks:** none found for llama.cpp on G6.
- Spec §7.5 and Phase 3 still name the Pixel 10 Pro for measurements.

## 7. Fit with the current app

The app: Flutter UI, Rust core, QuickJS runtime in an `isolatedProcess`; `minSdk` 36, NDK 30, release ABI arm64-v8a,
debug also x86_64 **[src]**.

| Layer | What goes there |
|-------|-----------------|
| Rust core (`core/`) | `ModelEngine` client; model slot, queue and cancel; recommended list, pins and SoC matching; Hugging Face file listing and commit resolution; download state and verification; memory policy; host functions `engine_open/read/abort` in their own module, with an interface version bump, authorized as `call /model/<provider>`; no daily money budget for local calls |
| Engine processes (§7.3) | Isolated service: llama.cpp with its shim, on CPU. `:engine`: LiteRT-LM with GPU and CPU fallback (later NPU) for every `.litertlm` file, over its C API (in the fallback, a Kotlin host), and llama.cpp when a model runs on GPU. Own native libraries; neither starts the Rust core (nor does `:downloader`). Binder to the core; a crash becomes a turn error, and the core remembers the file and backend that crashed so they are not retried blindly |
| Kotlin / Android | Download library in `:downloader`; manifest native libraries; device SoC and RAM facts; keep-alive under `AgentService` |
| Runtime (`runtime-js`, not `builtins/`) | A pi-ai `createProvider` with its own `stream`/`streamSimple` (start, updates, done or error), and later `classifiers` (§7.4), beside the custom providers in `src/providers.ts`. pi-ai and pi-durable 1.11.0 are both current |
| Flutter UI | Model list: recommended models, "add from Hugging Face" (§7.2), download, pause, delete, size, fit, tool support, status, backend (CPU/GPU), MTP; the NPU disclaimer |

- pi-ai's "Custom Providers" (README) is the upstream seam; nothing needs a fork. Its `llama-cpp-classify` and
  `typesafe-system-one` APIs talk HTTP to `llama-server`, so local decision models need their own classifier API (§7.4)
  **[src]**.
- A local HTTP server with the OpenAI-compatible provider is **not** recommended: Rust egress blocks loopback by
  default, and any app on the phone can reach a loopback port **[inf]**.
- **Offline (owner decision 34):** self-modification must work with no network from install. A downloaded model is
  optional and cannot be that guarantee; nothing in self-modification may require one.
- **Prompt budget** (spec §7.5 rules still apply): stable prefix; deferred tools with `tool_search` and about 5-10
  visible; per-model compaction; canonical history. The size of v2's current prompt was not measured here.
- **Data compatibility:** from the first release that ships them, these are stored formats that later releases must
  migrate: model records (repo, requested revision, resolved commit, file list with roles (weights, drafter, later projector), sizes and SHA-256 (published or computed), file
  format, recommended or user-added, what inspection found, the user's context setting, tool-check result, crash marks),
  download records, and the model directory's layout (name files by SHA-256, never by a repo's file path). A record
  must stand on its own: an app update that changes or drops a recommended entry can't orphan a downloaded model.

### 7.1 Designing for image input

**What exists upstream and in the app:**

- **LiteRT-LM v0.21.0** takes images through the C API: a message content part `{"type": "image", "blob" | "path"}`
  (or raw bytes as `LiteRtLmInputData`), after the engine is created with a vision backend; a per-image vision token
  cap can be set; the vision adapter runs on CPU only **[src]** (the vision backend itself can be GPU: Google's guide
  shows `visionBackend = Backend.GPU()` **[gdoc]**). It decodes with `stb_image` **[src]**.
- **Gemma 4 E2B `.litertlm`** (`@c6a1202a`): the generic, `-gpu` and Tensor G6 files each contain a vision encoder and
  adapter **[src]** (file headers), so image input needs no extra download. Whether the G6 vision encoder runs on the
  NPU was not established. The card says vision is loaded on demand **[doc]**.
- **llama.cpp** does images through `mtmd` with a separate projector (`mmproj`) GGUF. `llama-cpp-2` 0.1.161 wraps it
  behind the `mtmd` feature (load from a file path, capability query, bitmap from bytes or RGB, tokenize, evaluate) and
  calls that API experimental **[src]**. The vendored llama.cpp has Gemma 4 projectors, needs non-causal decoding for
  Gemma 4 images, and uses M-RoPE for some models, where positions differ from token counts **[src]**. Its buffer
  decoder reads JPEG, PNG, BMP and GIF; WebP needs ffmpeg **[src]**.
- **Projector sizes** **[src]**: Gemma 4 E2B about 986 MB (F16; a `ggml-org` Q8_0 is 557 MB), Qwen3.5 2B 668 MB and 4B
  672 MB (F16). Template and projector support for the exact pinned files was not run.
- **pi-ai 1.11.0:** `Model.input` lists `"text"` and `"image"`; images are `{type: "image", data: <base64>, mimeType}`
  in user messages and tool results; for a text-only model pi-ai replaces them with a placeholder; `Model.inputLimits`
  carries per-model resize limits **[src]**.
- **The app** already handles images: composer attachments and tool results are fitted with Pi Durable's `fitImage`
  to the model's limits, decoded only in the isolated converter process, stored as references and put back into each
  request within a budget (`runtime-js/src/builtins/attachments/`, `image-budget.ts`, `image-processor.ts`) **[src]**.
  The converter passes an upright PNG, JPEG, GIF or WebP within limits through unchanged, and can be told to re-encode
  **[src]**.

So the follow-up needs no new UI path or upstream change: the local provider receives the same content parts as a
cloud provider.

**Design in the first version** (costly to change later):

- The engine protocol carries a message's content as a list of typed parts, in user messages and tool results, not as
  one string. Version 1 sends only text parts and refuses unknown types.
- Binary data travels out of band, by file descriptor or `SharedMemory`, with parts referring to it: a Binder
  transaction buffer is 1 MB **[doc]**
  ([TransactionTooLargeException](https://developer.android.com/reference/android/os/TransactionTooLargeException)).
  The isolated engine gets descriptors, never paths.
- A model and its download are a **list of files with roles** (weights, projector), each pinned by size and
  SHA-256, ready only when all required ones verify. Model and download records are stored formats.
- Capabilities are data: the artifact declares its input types, the engine reports them at load, and the provider's
  `Model.input` comes from them (`["text"]` in version 1).
- Load parameters name the wanted inputs (LiteRT-LM fixes the vision backend at engine creation), and the memory
  estimate is a sum over the loaded parts, so a projector is one more term.
- Prefix reuse and checkpoints identify input by content part, not by token ids alone, and track positions separately
  from token counts.

In an isolated process `mtmd` can't open a projector by name (§7.3), so image input on llama.cpp also needs an upstream
way to load one from a descriptor. That is the one part of the follow-up that is not only app code.

**Can wait:** linking `mtmd`; shipping or downloading projectors; the vision backend choice per device; image token
budgets and resize limits per model; having `image_prepare` deliver only JPEG or PNG to local models (neither engine's
decoder takes WebP, and re-encoding keeps untrusted originals away from the engine's decoder **[inf]**); passing image
parts through the llama.cpp shim as `media_marker` parts, with a random marker per request so user text can't collide
with it **[inf]**; and testing whether both engines accept images in tool results.

### 7.2 Any Hugging Face model (decision L)

**Flow.** The user types or pastes a repo id or URL in the model screen; the app lists the `.gguf` and `.litertlm`
files; picking one shows size, fit, license tag, tool support and the notes below before "Download". No search in the
first version.

**Trust** (decision O). A file the user picks is locked down no more than a recommended one. "Recommended" and "not
tested by PiDroid" are information. Before the user chooses, the screen says whatever applies:

- It runs with access to PiDroid's data, so a malicious file could read it (every `.litertlm`, and a GGUF on GPU,
  recommended or picked; §7.3).
- It can't be checked against a published hash.
- It has no chat template, so replies may be poor.
- It declares no tool calling.
- It probably won't fit, or PiDroid hasn't tested it.

**Who can start it.** Only the user. Downloads, recommended or picked, start only from the model screens through the
core's UI API. No host function exists for it in the agent runtime,
codemode or extensions, and no A2UI action, deep link, share-in or model output starts a download or fills in the
screen. The owner's reasoning (§2 L) rests on this, so it needs its own tests.

**Resolving and checking** **[src]** (live responses, 2026-12-25; API in Hugging Face's
[OpenAPI](https://huggingface.co/.well-known/openapi.md)):

1. `GET /api/models/<repo>/revision/<rev>` gives the commit (`sha`) and `gated`.
2. `GET /api/models/<repo>/tree/<commit>?recursive=true` (paged by a `Link` header) gives each file's `size` and, for
   large files, `lfs.oid`. `POST .../paths-info/<commit>` does the same for named files.
3. `lfs.oid` **is the file's SHA-256**; it equals `X-Linked-ETag` on the resolve response. Files stored on Hugging
   Face's newer Xet storage carry it too (the CDN's own `ETag` is a different, Xet hash, and is not the one to check).
4. Rust builds `https://huggingface.co/<repo>/resolve/<commit>/<file>` from validated, percent-encoded parts, records
   repo, revision, commit, size and SHA-256, and marks the model ready only when the downloaded bytes match the recorded
   size and hash.

- **No published SHA-256** (no `lfs` entry: only a git blob SHA-1): say it can't be checked against a published hash and
  let the user continue. Compute the SHA-256 while downloading and record it, marked as computed, so that later changes
  to the file are caught. Rare for real models: they are above the 10 MB where Hugging Face asks for large-file storage
  **[doc]**.
- The hash proves the file is what the repo published at that commit, not that the file is safe or good.
- **Redirects:** `resolve` answers 302 to `us.aws.cdn.hf.co` for large files, and 307 to a path on `huggingface.co` for
  small ones **[src]**. Hugging Face [documents](https://huggingface.co/docs/hub/models-downloading) a list of storage
  and CDN hosts that varies by region and "may change", recommends allowing the `hf.co` and `huggingface.co` suffixes,
  and publishes the list at `/.well-known/meta.json` **[doc]**. So: `huggingface.co` or `*.hf.co`, HTTPS only, for every
  download. The S3
  hosts in that file are not needed for downloads **[inf]**.
- **Anonymous limits:** 3000 resolve and 500 API requests per 5 minutes per IP **[doc]**, plenty. There is also a
  30-day download-volume quota: a response here carried `X-HF-Warning: egress-limits`, saying anonymous downloads will
  be throttled or blocked past it **[src]**. Show a 429 or block as what it is.

**Gated repos and tokens.** The API lists a gated repo's files, but `resolve` answers 401 `GatedRepo` without a token
**[src]**. The user must also accept the repo's terms on the website. **Left out** (decision K): detect `gated` and say
that models needing a Hugging Face account are not supported.

**Technical limits** (the app can't run or fetch these, whoever picked them)

| Case | Handling |
|------|----------|
| Not GGUF or `.litertlm` (check the magic bytes too) | No engine reads it |
| Split GGUF (`-00001-of-0000N.gguf`) | Not in the first version. llama.cpp takes splits as paths **[src]**, which an isolated process can't open; files a phone can run are usually published whole **[inf]** |
| Projector (`mmproj*`), drafter (`mtp-*`) and adapter files | Not models on their own, so not listed as such. A drafter in the same repo that matches the picked model is offered with it (size shown); projectors belong to the image follow-up (§7.1) |
| `-web.litertlm` and other web builds | Marked "won't run" (by name; **[inf]**) |
| Unsupported architecture or model type | Load fails: "needs a newer engine than this app has" |
| Gated or token-only repo | Not supported (decision K) |
| Not enough free space | The download can't start |

**NPU-compiled `.litertlm`:** one check for every file, recommended or picked. If it matches the phone's chip, allow it,
labelled "not tested by PiDroid" if it hasn't been. If it can't run on this chip, say so. The file's own NPU brand and
SoC decide (§5, `c/model_info.h`); before download only the name hints at them **[inf]**. A file that names no chip is
allowed and labelled untested. A picked NPU file has no CPU or GPU fallback file unless the user downloads one. Until
NPU support is built (§2 I), no NPU file runs.

**Settings for an unlisted model.** Each is derived by the same rules as for a recommended file, shown, and labelled
"not tested by PiDroid".

| Question | llama.cpp (GGUF) | LiteRT-LM (`.litertlm`) |
|----------|------------------|--------------------------|
| Runtime | By file format; the user doesn't choose it | Same |
| Backend | Per-model CPU (isolated) or GPU (`:engine`) switch; default by the phone's GPU (§7.3) | GPU with CPU fallback, `:engine` |
| MTP | Bundled head (from the GGUF's metadata) or a matching `mtp-*.gguf`; else off | The file says (§5) |
| Context | Start at 8192, capped by the model's `<arch>.context_length` (that is the trained maximum, not what fits; Qwen3.5 4B says 262144 **[src]**). User can change it. Warn below 8192 | The file's own limit; many community builds are fixed at 4096 (§5) |
| Chat template | The GGUF's `tokenizer.chat_template`. Missing: offer llama.cpp's ChatML fallback **[src]**, warning that replies may be poor | The file's Jinja template or legacy prompt affixes **[src]**. Neither: can't run, because the C API takes no replacement template (`c/engine.h` only turns templating on or off) **[src]**/**[inf]** |
| Tool calling | `common_chat_templates_get_caps` reports `supports_tools` and `supports_tool_calls` from the template, and a generated parser handles unknown formats **[src]** | The file's `supports_function_calling` and model type (§5) |
| Vision | Not in version 1; later a projector from the same repo | Declared by the file; not used in version 1 |

- **What the user sees for tools.** Template or file declares none: warn that the model can't use PiDroid's tools (it
  can only reply in text: no acting, reading files or changing the app), and let the user choose it as the agent's model.
  No turn needs a tool call: nothing in `runtime-js/src` or `core` forces a tool choice, a text reply is an ordinary
  turn, and the Tinfoil provider already runs models that can't call tools by leaving the tools out of the request
  (`runtime-js/src/builtins/tinfoil/provider.ts`) **[src]**. The local provider does the same. Declared: run a short
  probe after download (ask it to call a dummy tool and check the parsed call) and show "tool check passed" or "failed;
  the agent may not work". A pass is not the 84-of-100 bar (§9).
- **Where inspection runs.** Parsing an unvetted file is the risk, so GGUF metadata is read in the isolated engine and
  `.litertlm` files with LiteRT-LM's `model_info` in `:engine`; neither is parsed by native code in the core.
- Before download, only the API is needed: size and SHA-256 per file, and for GGUF repos a `gguf` summary
  (architecture, trained context, template) **[src]**. That summary is per repo, not per chosen file, so it is a hint.

**Memory fit and space**

- **Free space:** a download can't start unless the file plus a margin fits; the size is known from the API. Staged and
  existing files count.
- **Estimate:** file size (weights) + KV cache + compute buffers + margin, against the phone's RAM and the per-app
  limit. For GGUF the KV cache follows from context, layer and head counts in the metadata (hybrid and recurrent models
  differ). llama.cpp's own `fit_params` is no substitute: it fits **device** memory, "assumes system memory is
  unlimited", and takes a path **[src]**. LiteRT-LM publishes no estimate; use file size and refine after a first load
  **[inf]**.
- **What the user sees:** "Fits", "Tight" or "Probably won't fit on this phone", with the numbers. It is a warning, not
  a block (decision L); "won't fit" asks to confirm. A load that dies becomes "ran out of memory or crashed: try a
  smaller context or model", is remembered, and is not retried automatically. The thresholds come from the spike.

### 7.3 Engine isolation

Android's policy for isolated processes **[src]**
([`isolated_app_all.te`](https://android.googlesource.com/platform/system/sepolicy/+/refs/heads/main/private/isolated_app_all.te),
AOSP `main`; the phone's build was not checked):

- It may `read`, `write` and `mmap` a file passed to it as a descriptor, but **never `open`** an app data file, by any
  path, so `/proc/self/fd/N` doesn't help **[inf]**.
- **No GPU:** `neverallow ... gpu_device:chr_file { rw_file_perms execute }`. The one exception,
  `isolated_compute_app`, is a platform type an ordinary app can't ask for **[inf]**. It also can't reach vendor
  services, which likely rules out the NPU **[inf]**.
- No network sockets and no data directory: the point of using it.

**llama.cpp:** the process follows the backend.

| Run | Process | Why |
|---|---|---|
| CPU (chosen for that model, or the default: any GPU and driver not yet checked) | Isolated service | Isolation costs nothing on CPU |
| GPU (chosen for that model, or the default on a checked GPU) | Ordinary `:engine` | An isolated process can't open the GPU; the owner accepted this (decision J) |
| Reading metadata of an unvetted file | Isolated service, always | No GPU needed |

- Process split is by engine and backend, never by who picked the file (decision O). Every model has the same CPU/GPU
  switch with the same default. Before the user chooses GPU, or downloads a model that would default to it, the screen
  says that the file then runs with access to PiDroid's data.
- GPU faults can be worse than a process crash: #28214 reports phone reboots, which no process boundary stops.
  Remember the file and backend that was loading, and don't retry it on its own after a restart; the user can, after
  being told what happened (decision O).

What the isolated service takes:

- Load with `llama_model_load_from_file_ptr` on the descriptor (and `gguf_init_from_file_ptr` for inspection) **[src]**.
  `llama-cpp-2` 0.1.161 wraps neither and offers no way to build a `LlamaModel` from the raw pointer **[src]**: it needs
  a small upstream addition, or a `[patch]` until then. `llama-cpp-sys-2` binds all `llama_*` functions **[src]**.
- A Gemma 4 drafter is a second descriptor. No split GGUF. Image input later is harder: `mtmd_init_from_file` takes a file name only (§7.1).
- Check in the spike that the `dynamic-backends` CPU variants load there **[inf]**.

**LiteRT-LM:** the ordinary `:engine` process, for every file, because it needs the GPU. It takes model paths.

- **Accepted risk:** a malicious `.litertlm` file, picked or recommended, that exploits a parsing bug runs with
  the app's UID. It could read the app's files and conversations, use its Keystore keys (and so open the sealed
  secrets), send data over the network, rewrite model records and downloads, and change the files the agent runs from.
  The separate process contains crashes, not this. The model picker says so plainly for every `.litertlm` model,
  recommended ones too: it runs with access to PiDroid's data, so a malicious one could read it.
- **Why the two differ on CPU:** llama.cpp's GGUF parser has had memory-safety CVEs, including
  [CVE-2026-27940](https://nvd.nist.gov/vuln/detail/CVE-2026-27940) and
  [CVE-2026-33298](https://security-tracker.debian.org/tracker/CVE-2026-33298), both fixed before the pinned build
  b11429 **[web]**, and others reported by Cisco Talos in 2024. No LiteRT-LM CVE was found, which does not prove it
  safe: it is native code, and TensorFlow Lite's model parsing has had CVEs such as CVE-2020-15208.

### 7.4 Decision models

**The term has one clear meaning upstream.** A decision model reads a `state` (text or JSON, sometimes images) and
typed questions (yes/no, choice, score) and returns each answer with probabilities, without generating text. The idea
and wire format come from TypeSafe's Jev "System One" API.

| Upstream | What it has |
|---|---|
| pi-ai 1.11.0 (the app's version and the latest) | README "Classification": "Decision models (model type `"classifier"`)". `models.classify(model, {state, images?, questions})` with `bool`, `choice` and `score` questions; custom providers register `classifiers`; catalogs of hosted decision models; `typesafe-system-one`, `openai-decisions`, `pi-decision` and `llama-cpp-classify` APIs **[src]** |
| llama.cpp | Native support for about twenty decision model families (OpenJev, Kev, Laya, Clef, LFM d1 and others) behind `POST /v1/systemone`; a GGUF names its type in `<arch>.decision.type`. The code is in `tools/server/server-decision.cpp`, not in `libllama` **[src]** |
| LiteRT-LM 0.21.0 | `c/decision_engine.h`, experimental: noul, choice and score over any chat model, by next-token probabilities of option labels. Text only, 2 to 26 options or levels, calibrated only for Gemma 4 **[src]** |
| Google MediaPipe [Decision Maker](https://developers.google.com/edge/mediapipe/solutions/decision/decision_maker) | A separate Android library (`com.google.mediapipe:tasks-decision`) running Laya, GLiNER2.5-Decide, EmbeddingGemma 2 and Gemma 4, CPU or GPU **[gdoc]** |
| Hugging Face | Many published models under the `decision` and `decision-model` tags (Liquid's d1 family, Kev, Laya, community `litert-community` conversions) **[web]** |

pi-durable adds nothing of its own, but its code mode already gives scripts `models.classify()` over every registered
provider, and the app has that on **[src]** (`runtime-js/src/builtins/codemode/index.ts`). The app's Tinfoil provider
already registers hosted decision models. So a local classifier registered on the local provider is usable by scripts
with no new tool. Nothing else in the app calls `classify` **[src]**. Its use on a phone: routing, triage and yes/no
checks that are private, offline, free and quicker than a chat turn, including while chat uses a cloud model **[inf]**.

**Design, both engines**

- The provider offers `classifiers` with one local classifier API. The engine protocol gets a `decide` request beside
  `generate`; answers come back in pi-ai's `ClassifierResult` shape. Same approvals, no money budget, same isolation
  rules as §7.3 (by engine and backend).
- A model record says what it can do: chat, decisions or both, read at inspection (GGUF `decision.type`; for
  `.litertlm`, any file with a prompt template). Some GGUF decision models can't generate text at all (Clef), so they
  must not be offered as chat models.
- **LiteRT-LM:** call the C decision engine, created from the loaded chat engine, so the recommended Gemma 4 E2B
  answers decisions with no extra download or weights. This is the small half. The API is experimental.
- **llama.cpp, chat models:** label scoring in the shim, the same method pi-ai's `llama-cpp-classify` uses against a
  server, on the loaded weights.
- **llama.cpp, decision models:** compile `server-decision.cpp` (and what it needs from the server's common code) into
  the shim, from the same llama.cpp revision as the crate, rather than rewriting each family's prompt and readout. It
  was not compiled here. The crate's revision (b11429) knows OpenJev, Lev, Kev, Nimble, Laya and Clef; LFM d1 and the
  newer families need `llama-cpp-2` past 0.1.161 **[src]**.

**Limits to expect**

- LiteRT-LM's engine renders its own prompts, so a model trained on a particular decision prompt (for example
  `litert-community/decider-0.8b`, a `.litertlm`) may answer worse through it **[inf]**. The `.tflite` and `.task`
  decision conversions (d1-Omni, MNN-Pocket, Laya) are not LiteRT-LM files; running them means MediaPipe (question Q)
  or a custom host, neither proposed now. So on LiteRT the first decision support is **label scoring by chat models**,
  not native decision models.
- Label-scoring probabilities from a chat model are a judgement, not a calibrated measure, outside Gemma 4's fitted
  temperature.
- A separate decision model competes with the chat model for the one-model slot. Either use the loaded chat model, or
  allow a second small slot after measuring memory: Kev-0.8B Q8_0 is 812 MB
  ([ggml-org](https://huggingface.co/ggml-org/Kev-0.8B-GGUF), Apache-2.0), d1-2B Q4_K_M 1.10 GB and d1-omni-600M Q8_0
  407 MB ([Liquid](https://huggingface.co/LiquidAI/d1-2B-GGUF), LFM 1.0 license) **[web]**. None was tested.

**Scope:** the first follow-up after local chat, not part of the first version (owner, §2 P).
The first version only makes room: a request type in the engine protocol, a capability field in the stored model
record, and no assumption that a model can chat. The follow-up in order: LiteRT-LM decision engine and llama.cpp label
scoring; then native GGUF decision models and recommended entries.

## 8. Licenses

| Component | License |
|-----------|---------|
| LiteRT-LM, LiteRT | Apache-2.0 **[src]** |
| Tensor NPU runtime | Apache-2.0 tag **plus** the SDK terms in §6 |
| llama.cpp | MIT **[src]** |
| `llama-cpp-2` | MIT or Apache-2.0 **[src]** |
| Ensu | AGPL-3.0: don't copy code **[src]** |
| Gemma 4 LiteRT repo | Apache-2.0 **[doc]** |
| AI Edge Gallery | Apache-2.0 **[src]** |
| llamadart, llamadart-native, litert-lm-native | MIT **[src]** |
| Decision models | Kev: Apache-2.0; Liquid d1: LFM 1.0, with the revenue clause (§5) **[web]** |
| Recommended models and drafters | Gemma 4, Qwen3.5, MiniCPM5-2B: Apache-2.0 in the Hugging Face card data, all ungated **[src]**; the Gemma 4 cards link a "Gemma 4 license" page on ai.google.dev, labelled Apache 2.0 **[doc]**, which now redirects to the blocked `gemma.ai` and was not read. Check again when pinning |
| Models the user picks | Any license. Show the repo's license tag before download; the app distributes no weights |

V1 code is the owner's own repository. Ship third-party notices for whatever is linked.

## 9. Risks, and what only the phone can settle

On-device only (an emulator says nothing):

1. llama.cpp on Vulkan: correct output, speed (prefill and decode) and stability on the G6 (§5).
2. Whether LiteRT-LM's GPU backend loads Gemma 4 and produces correct text on the G6's PowerVR GPU, and with a vision
   backend for the image follow-up.
3. NPU initialisation on G6 from `:engine`, the context it accepts (4096 or 8192, §6), what a failure looks like, and whether the fallback to CPU or GPU holds.
4. Prefill and decode speed per runtime and backend against spike 3.1's bar (15 tok/s decode, 200 tok/s prefill),
   including which llama.cpp CPU variant wins (armv9 and SME against Ensu's armv8 set) and the best thread count.
5. Peak memory for 2.5-5 GB models under Android 17's memory limiter, and whether the process survives in background.
6. Tool-call accuracy on PiDroid's real tool set (at least 84 of 100), with thinking off honoured.
7. Grammar aborts during sampling.
8. Thermal throttling over a long agent turn.
9. UIDT resume and metered-network behaviour on a multi-gigabyte download.
10. llama.cpp in an isolated process: loading from a passed descriptor with its CPU backend variants.
11. The memory-fit thresholds, and what happens on screen when a model is far too big.
12. MTP per runtime and backend: does the drafter load, what speed on agent turns with tool calls, what memory.
13. LiteRT-LM on the GPU with long prompts: whether it beats the CPU over a whole agent turn, given slower generation
    (§4a).
14. Decision accuracy of the chosen chat model on real questions, and the latency of `decide`.

Other risks: llama.cpp GPU on PowerVR may stay broken or slower than CPU through the first release, so the owner's
GPU requirement is met there by LiteRT-LM only; NPU support ships while Google's terms question is open (§6), so an answer against it means removing it
from releases; both upstreams change fast (re-check versions when work starts); the shim uses llama.cpp's internal C++
API and breaks on upgrades (the symbol check catches part of this); small models may be too weak for the full agent
loop. With any model allowed: hostile or broken files reach native parsers (an exploit of a `.litertlm`, or of a GGUF on GPU, is not
contained, §7.3), a file with no published hash rests on what was first downloaded, many
files will not load or not call tools, and "tool check passed" can be over-read.

Blocked by the cloud environment's network policy (checked 2026-12-25):

| Hosts | Needed for |
|-------|------------|
| `huggingface.co` (partly) | Anonymous API rate limit reached near the end of the decision-model survey; not retried, so some model cards, sizes and licenses there were not read |
| `gemma.ai` | Gemma docs and license page (`ai.google.dev/gemma/...` is allowed but redirects here) |
| `blog.google`, `developers.googleblog.com`, `android-developers.googleblog.com`, `deepmind.google` | Google's Tensor, LiteRT and Gemma announcements |
| `source.android.com` | Android platform docs (`developer.android.com` is reachable) |
| `discuss.huggingface.co` | A forum thread on download hosts (the official docs page was read instead) |
| `docs.rs` | Crate docs (the crate source was read instead) |
| `forums.imgtec.com` | An Imagination developer forum thread on wrong k-quant results on the DXT GPU |
| `www.reddit.com`, `news.ycombinator.com`, `arxiv.org` | Field reports and model papers |
| `liquid.ai`, `docs.liquid.ai`, `openbmb.cn`, `modelscope.cn`, `qwenlm.github.io` | Model vendors' own pages (Hugging Face cards were read instead) |

GitHub issue and PR pages of llama.cpp and llamadart were read through a summarising fetch tool (the GitHub API is
limited to this repository), so their details are not verbatim; llama.cpp's code and history were read directly.

`ai.google.dev` was re-checked after the owner allowed it: its LiteRT-LM pages redirect to the developers.google.com
pages already read, so no LiteRT-LM claim changes.

Device specs rest on search summaries, which the owner accepts (§2 H). Not verified: third-party reports of PowerVR misdetection and an E4B crash on Tensor G5
(LiteRT-LM #1681, #2566; LiteRT #12636; search summaries only); template quality of the community conversions.
Model scores are vendors' own. Community LiteRT-LM context limits and phone results are from model cards, not from
reading the files. Gallery was read, not built or run. No model was run.

## 10. Suggested next steps

1. Update `pid-u6m1`, spec §7.5 and its "Process layout" proposal, which accepts in-process inference and a catalog
   shipped in the app: engine processes and isolation (§7.3), GPU and MTP (§5), the recommended list plus any Hugging
   Face file (§7.2), Pixel 11, NPU in releases, context limits, the content-part protocol (§7.1).
2. **Spike on the phone, before design.** First the zero-code checks: Gallery with Gemma 4 E2B on GPU, speculative
   decoding off and on; llama.cpp's own tools on Vulkan at upstream HEAD, with and without the variables and #34839,
   against CPU (§5). Then a throwaway harness with Gemma 4 E2B: GPU and CPU on LiteRT-LM (through the C API from Rust,
   which also tests that route) and llama.cpp, at 8K context or more, with MTP off and on, speed, peak memory and the
   100-case tool set. Run the tool set on MiniCPM5-2B and Qwen3.5 4B MTP (and Bolt E2B) too, then E4B's peak memory.
   This is spike 3.1 plus spike 3.2. Also load a GGUF from a passed descriptor in an isolated service (§7.3), and
   calibrate the fit estimate (§7.2). The NPU (including its real context limit) can be measured with the NPU ticket;
   keep NPU speed numbers out of the repo. The harness attaches a ggml thread pool (§4a), times LiteRT-LM GPU
   against CPU on a long prompt, and tries LiteRT-LM's decision engine on Gemma 4 E2B (§7.4).
3. Measure v2's real system prompt and tool schema size; set the context target from it, and decide what the NPU path
   needs (§6).
4. Then, as separate tickets: download library with the redirect check; `ModelEngine`, the isolated engine service and
   llama.cpp (with the `llama-cpp-2` descriptor loading); llama.cpp Vulkan in `:engine` with the GPU check; MTP in both
   engines; the `:engine` LiteRT-LM engine with GPU and CPU fallback; pi-ai provider and
   UI; recommended list and pin script; "add from Hugging Face" (resolve, inspect, fit, tool check), with tests that
   only the UI can start a download. **After GPU works:** NPU support (runtime
   libraries, exact-SoC matching, fallback, disclaimer, context profile). Later: move to `llama-cpp-2` 0.1.162 and
   evaluate the watch list.
5. Follow-ups: decision models (§7.4), then image input (§7.1).

## Sources

- llamadart: <https://github.com/leehack/llamadart> `@ef84025`, `llamadart-native@69f666f` (its build files and
  `patches/`), `litert-lm-native` README.
- Decision models: `@earendil-works/pi-ai` 1.11.0 (README, `dist/types.d.ts`); llama.cpp `@0376b39f9`
  `tools/server/README.md`, `common/common.h`, `server-decision.h`; LiteRT-LM `c/decision_engine.h`,
  `runtime/core/llm_decision_engine.cc` and the v0.21.0 release library; developers.google.com MediaPipe Decision Maker
  pages; Hugging Face model listings and cards.
- V1: this repository's history; `origin/claude/local-llm-llama-cpp-2f5ksi@8356e4af` and V1 `main`.
- Ensu: <https://github.com/ente-io/ente> `@2796c2d3`.
- LiteRT-LM: <https://github.com/google-ai-edge/LiteRT-LM> `@fc17a813` (main) and tag v0.21.0 (`a38b996`), its release
  asset `litert_lm_c_api-1.2.0.zip`; Maven `litertlm-android` 0.21.0.
- AI Edge Gallery: <https://github.com/google-ai-edge/gallery> `@8f9a716`, and its
  [1.0.25 release](https://github.com/google-ai-edge/gallery/releases/tag/1.0.25).
- Models: the Hugging Face repos named in §5.
- Hugging Face (read 2026-12-25): docs `hub/models-downloading` (proxy and firewall hosts), `hub/rate-limits`,
  `hub/models-gated`, `hub/security-tokens`, `.well-known/openapi.md`, `.well-known/meta.json`; live `/api/models` and
  `/resolve` responses.
- AOSP `platform/system/sepolicy` `main`, `private/isolated_app_all.te`.
- `llama-cpp-2` and `llama-cpp-sys-2` 0.1.161 sources from crates.io; LiteRT-LM v0.21.0 `c/engine.h`, `c/model_info.h`,
  `schema/model_info/`.
- Google's docs (read 2026-12-25): <https://developers.google.com/edge/litert/next/npu>, `.../next/litert_lm_npu`,
  `.../next/tensor-sdk`, `.../next/gpu`, and <https://developers.google.com/edge/litert-lm/android>, `.../overview`,
  `.../cpp`.
- llama.cpp PowerVR: issues #28214 and #28502, PRs #28341, #29038, #32400, #34839; llamadart PR #2434.
- MTP: V1 `af039c4e` and `8356e4af`; LiteRT-LM v0.14.0 and v0.21.0 source; llama.cpp `docs/speculative.md`,
  `docs/backend/OPENCL.md`, `common/speculative.cpp`, `common/sampling.cpp`; the Gemma 4 LiteRT model cards and file
  headers; the `ggml-org` and `unsloth` Gemma 4 and Qwen3.5 MTP repos.
- LiteRT: <https://github.com/google-ai-edge/LiteRT> `@5ae4deeb`; Maven `litert` and
  `litert-npu-runtime-google-tensor` 2.5.0.
- llama.cpp: <https://github.com/ggml-org/llama.cpp> `@5090ef2`, and `@d812350` as vendored.
- llama-cpp-rs: <https://github.com/utilityai/llama-cpp-rs> `@6edb00f`; crates.io `llama-cpp-2` 0.1.161.
- Image input: npm `@earendil-works/pi-ai` and `pi-durable` 1.11.0; the Hugging Face repos
  `litert-community/gemma-4-E2B-it-litert-lm`, `unsloth/gemma-4-E2B-it-GGUF`, `ggml-org/gemma-4-E2B-it-GGUF`,
  `unsloth/Qwen3.5-2B-GGUF` and `unsloth/Qwen3.5-4B-GGUF`.
