# llama.cpp as a second local-LLM runtime, alongside LiteRT-LM

**Status:** design (2026-07-31), pending approval.
**Branch:** `claude/llama-cpp-backend-eval-tski0q`.
**Builds on:** [`2026-07-24-local-llm-litert-design.md`](2026-07-24-local-llm-litert-design.md) (the plugin, the `pidroid-local` provider seam, the wire protocol this spec extends), [`2026-07-31-local-model-variant-coexistence-design.md`](2026-07-31-local-model-variant-coexistence-design.md) (the per-variant slot layout this spec adds a dimension to).
**Evidence:** [`../decisions/2026-07-31-llama-cpp-android-build-spike.md`](../decisions/2026-07-31-llama-cpp-android-build-spike.md) — the build-integration spike that established feasibility and cost. Read its §2 and §6 before starting Task 1.

## Goal

Run GGUF models on-device through llama.cpp, alongside the existing LiteRT-LM engine, without
disturbing the `pidroid-local` provider seam, the download/catalog machinery, or the LiteRT-LM path.

Two things motivate it. GGUF is where the open-weights ecosystem actually publishes — the LiteRT-LM
catalog is four community conversions, one of which we had to convert ourselves
(`scripts/model-conversion/`) to get a usable chat template. And llama.cpp gives us **real tool
calling**: `docs/architecture/local-llm.md` records that a stripped-template `.litertlm` artifact
returns tool calls as plain text, and even a jinja-preserving one depends on
`enableConversationConstrainedDecoding` behaving. llama.cpp ships per-model-family tool-call grammars
and parsers, which is the difference between "the agent sometimes works" and "the agent works".

## Decisions taken

- **The runtime is a catalog property, not a global setting and not file-extension sniffing.**
  See "Why not a global setting" below — both alternatives from the original framing are rejected,
  with reasons.
- **One plugin, two engines, one lock.** `tauri-plugin-local-llm` gains a llama.cpp engine beside the
  LiteRT-LM one rather than a second plugin being created.
- **The llama.cpp engine is pure Rust, in the plugin's existing Rust core.** No Kotlin, no JNI, no
  Gradle module. This is a genuine architectural divergence from the LiteRT-LM path and is justified
  below.
- **Desktop support falls out and we take it.** `desktop.rs` stops being a stub for GGUF models.
- **v1 is text-only, single-file quants, no speculative decoding** — matching where LiteRT-LM started.
  `mtmd` multimodal, multi-part GGUF splits, and draft-model speculative decoding are explicitly out.

## Current state

- `tauri-plugin-local-llm` exposes six commands (`src/lib.rs:56-118`): `load_model`, `generate`,
  `cancel_generation`, `unload_model`, `status`, `get_device_soc`. `mobile.rs` forwards each to the
  Kotlin `LocalLlmPlugin`; `desktop.rs` rejects every one with
  `UNSUPPORTED_PLATFORM: local-llm is Android-only in v1` (`desktop.rs:12`).
- The wire types in `src/models.rs` are runtime-neutral already in the parts that matter: `LlmEvent`
  (`models.rs:83-111`) is `TextDelta | ThinkingDelta | ToolCall | Usage | Done | Error`. That union is
  a near-exact match for what llama.cpp's OpenAI-compatible streaming parser emits, which is why this
  spec does not change it.
- `LlmEngineHost.kt` (1241 lines) holds the LiteRT-LM engine: a single `Mutex`, one live
  `Conversation`, and ~350 lines of prefix-delta machinery (`ConversationSignature`, `IngestedEntry`,
  `appendPlan`, `rebuildPlan`) whose `EngineTurn` role-matching cap is documented at `:753` as a
  known-weaker guarantee than content matching.
- `local-model-provider.ts` resolves a catalog entry for `model.id`, calls `ensureModelLoaded`
  (`:299-311`) then `plugin:local-llm|generate` with a `Channel`, and adapts events via
  `pumpEventsToStream` (`event-adapter.ts:225`). It knows nothing about engines.
- `catalog.ts` hardcodes the artifact filename: `modelRelativePath` returns
  `models/<id>/<soc>/model.litertlm` (`:388-390`).
- `response-text-scanner.ts` exists because LiteRT-LM gives no reasoning channel on stripped-template
  artifacts and no stop-sequence knob (`docs/architecture/local-llm.md` "Output text is scanned").

## Why not a global setting, and why not extension sniffing

The original framing offered "a global setting or automatically decided based on the type of model
being loaded (GGUF vs LiteRT-LM)". Both are rejected:

**A global setting is unsound.** It permits the combination "runtime = llama.cpp, selected model =
`.litertlm`", which cannot load. The UI would have to defend against a state the data model allows
but reality does not.

**Extension sniffing is too late.** The runtime must be known *before download*, not at load: the
filename (`model.gguf` vs `model.litertlm`) is part of the path
`modelRelativePath` builds, and the download URL comes from a catalog entry that must already know
which artifact it is fetching. Sniffing can only tell you about a file that already exists.

The runtime is therefore a **catalog field**, because it also determines four things the catalog
already carries and which differ per runtime:

| Field | Under LiteRT-LM | Under llama.cpp |
|---|---|---|
| `backends` | `npu`/`gpu`/`cpu` | Android: `cpu` only (per the reference implementation). Desktop: Vulkan/Metal |
| `contextWindow` | Baked into the artifact at conversion (`cache_length`; see `catalog.ts:180`) | A **load parameter** (`n_ctx`) we choose, trading RAM for context |
| `thinking` | True only for a jinja-preserving conversion; otherwise the control is inert | Comes from the GGUF's own template; the parser reports `reasoning_content` separately |
| `toolCalling` | Aspirational — depends on the conversion | Real, via llama.cpp's per-family grammars and parsers |

Platform availability differs too: LiteRT-LM is Android-only, llama.cpp runs everywhere. A single
global toggle cannot express any of this.

**Extension sniffing survives as a load-time assertion, not as the selection mechanism.** GGUF has a
4-byte magic (`GGUF`); the engine asserts the file matches its declared runtime and fails loudly on
mismatch, rather than producing a confusing downstream error.

## Why Rust, not Kotlin

LiteRT-LM had to be Kotlin: it ships as a Kotlin AAR on Google Maven. llama.cpp is a C library, and
`llama-cpp-2` is a maintained Rust binding, so the plugin's **existing** Rust core can own it.

The spike (§2, §3) established that this works with no new build machinery: `cargo_mobile2` already
cross-compiles the plugin crate for Android, supplies `TARGET_CC`/`TARGET_CXX`/`TARGET_AR`, and
auto-packages `libc++_shared.so` into `jniLibs/` by reading `DT_NEEDED` off the cdylib. The reference
implementation needed ~200 lines of custom Gradle for the same result only because it is bolting Rust
onto a plain Kotlin app.

What this buys beyond simplicity: **`desktop.rs` stops being a stub**, so local models work in
`npm run tauri dev` and — the part that matters for our test policy — Playwright can drive real
on-device inference. Today `PIDROID_MOCK_LLM=1` has no effect on this provider (it never touches
`fetch`, see `docs/architecture/local-llm.md:90`), so E2E can only mock the `invoke` surface.

## Architecture

### 1. Runtime dimension in the catalog (`src/local-llm/catalog.ts`)

`AuthoredModelEntry` and `LocalModelVariant` gain `runtime: LocalLlmRuntime` where
`type LocalLlmRuntime = "litert-lm" | "llama-cpp"`. Existing entries take `"litert-lm"` explicitly —
no default, so adding an entry forces the author to choose.

`modelRelativePath(entry, soc)` becomes runtime-aware, appending the right filename:

```
litert-lm  ->  models/<id>/<soc>/model.litertlm
llama-cpp  ->  models/<id>/<soc>/model.gguf
```

This keeps the existing slot layout (`<soc>` segment) untouched — a device can still hold multiple
variants of one entry — and the orphan sweep (`orphan-sweep.ts`) keeps working because it parses
`(id, soc)` out of the path and is indifferent to the final segment. It does need to accept both
filenames rather than only `model.litertlm`.

`contextWindow` keeps its meaning for LiteRT-LM entries (a fact about the artifact) and becomes the
**requested `n_ctx`** for llama.cpp entries (a choice). Both are advertised to pi-ai identically, so
no provider change is needed; the difference is only in who decides the number.

### 2. Wire protocol: one new field, no new events

`LoadModelRequest` (`models.rs:5-16`) gains `runtime: String` (`"litert-lm" | "llama-cpp"`) and
`context_size: Option<u32>`. Nothing else changes:

- `LlmEvent` is unchanged. `ThinkingDelta` already exists for the LiteRT-LM "thought channel" case and
  maps directly onto the OpenAI-compat parser's `reasoning_content` delta. `ToolCall {id, name,
  argsJson}` maps onto its `tool_calls[]` delta.
- `LocalLlmRequest` is unchanged. `enable_thinking` maps to the parser's `chat_template_kwargs`;
  `constrained_decoding` maps onto whether the lazy grammar from the template result is installed.
  `max_tokens` and `temperature` already exist and become *actually enforced* on this path (the
  Kotlin host accepts-then-ignores `maxTokens`, per `local-model-provider.ts:220-225`).

Because the event union is unchanged, **`event-adapter.ts` and `request-mapping.ts` need no changes
at all**, and `response-text-scanner.ts` is simply not engaged on the llama.cpp path (the parser
separates reasoning for us, and llama.cpp honours the GGUF's EOG tokens, so the `STOP_MARKERS`
workaround has nothing to do).

### 3. Engine dispatch and the one-engine-at-a-time invariant

`mobile.rs` currently forwards every command to Kotlin. It gains a dispatch on the *currently loaded*
runtime, held in plugin state:

```
load_model(runtime = llama-cpp)  -> unload whatever is loaded (either engine), then load via Rust
load_model(runtime = litert-lm)  -> unload whatever is loaded (either engine), then forward to Kotlin
generate / cancel / unload / status -> routed to whichever engine is currently loaded
```

The invariant this protects is memory, not tidiness: both engines hold multi-gigabyte weights, and on
a phone loading a second before releasing the first is an OOM kill. A second plugin would have made
this impossible to enforce — two plugins, two independent locks, no shared view of what is resident.
That is the concrete reason for "one plugin, two engines".

`status()` gains `runtime: Option<String>` so callers can see which engine is live.

### 4. The llama.cpp engine (`src-tauri/plugins/tauri-plugin-local-llm/src/llama/`)

Four modules, mirroring the reference implementation's decomposition because it is a good one:

- **`model.rs`** — `LlamaModel::load_from_file` behind an `Arc`. Owns `n_gpu_layers`, `use_mmap`,
  `use_mlock`.
- **`context.rs`** — `LlamaContext` (via `self_cell`, since the context borrows the model) plus the
  `cached_tokens: Vec<LlamaToken>` that backs prefix reuse. Model and context have **separate
  lifetimes**: rebuilding a context to change `n_ctx` must not re-read a multi-gigabyte GGUF.
- **`generate.rs`** — prompt construction, the decode loop, sampling, cancellation.
- **`mod.rs`** — the process-global `LlamaBackend` (`OnceLock`) and the error enum.

#### Prefix reuse is six lines, and stronger than what LiteRT-LM gets

```rust
fn append_only_prefix_len(cached: &[LlamaToken], prompt: &[LlamaToken]) -> usize {
    if !cached.is_empty() && cached.len() < prompt.len() && prompt.starts_with(cached) {
        cached.len()
    } else { 0 }
}
```

Strict token-prefix extension, else clear the KV cache and re-decode. This replaces the entire
`ConversationSignature`/`IngestedEntry`/`appendPlan`/`rebuildPlan` apparatus, and it has **no**
equivalent of the `EngineTurn` weakness documented at `LlmEngineHost.kt:753`: the engine's own output
is literally in the token buffer, so there is nothing to approximate by role. A caller-inserted
assistant message simply breaks the prefix and costs a replay — never a silently wrong context.

The cache is invalidated on decode failure and on panic (`catch_unwind` around the generation body).

#### Templating and tool calls come from llama.cpp, not from us

This is the single highest-value part of the design, and it is why the tool-calling estimate is
moderate rather than large. `llama-cpp-2` exposes llama.cpp's own OpenAI-compat layer:

1. `model.apply_chat_template_oaicompat(&template, &params)` returns a `ChatTemplateResult` carrying
   `prompt`, `grammar`, `grammar_lazy`, `grammar_triggers`, `preserved_tokens`, `additional_stops`,
   `chat_format`, `parser`. Tools go in as `tools_json`; thinking as `chat_template_kwargs`.
2. `LlamaSampler::grammar_lazy_patterns(...)` installs the returned grammar so it constrains decoding
   **only after a trigger fires** — the model writes prose freely and is constrained to valid JSON
   only once it starts a tool call.
3. `result.streaming_state_oaicompat()` gives a `ChatParseStateOaicompat`; feeding it each decoded
   text run via `.update(text, is_partial)` returns OpenAI-format delta JSON containing `content`,
   `reasoning_content`, and `tool_calls[]` — already parsed, per model family, by llama.cpp.

So per-family tool-call syntax, reasoning separation, and stop handling are upstream's problem, not
ours. Our job is to map those deltas onto the existing `LlmEvent` union.

**This API surface is version-fragile** and must be pinned hard — see "Version pinning" below.

#### Sampling and stops

`build_sampler` composes penalties → grammar → top_k → top_p → temp+dist (or greedy at
temperature 0). Stop sequences come from the template result's `additional_stops` and are matched by
an incremental decoder that (a) buffers partial UTF-8 across token boundaries and (b) withholds a
trailing partial stop-sequence match until it can be resolved. That withhold-and-release behaviour is
the same contract `response-text-scanner.ts` already implements for the LiteRT-LM path: no output is
dropped, only delayed.

#### Cancellation

A `JobId` counter plus `HashMap<JobId, Arc<AtomicBool>>`, polled once per decoded token. The
existing `cancel_generation(requestId)` command maps the provider's `requestId` to the job. The
generation runs on `spawn_blocking` — decode is CPU-bound and must never occupy an async runtime
thread.

### 5. Provider changes are small and confined

`local-model-provider.ts` gains exactly two behaviours:

- Pass `runtime: entry.runtime` and `contextSize: entry.contextWindow` to `load_model`.
- Include the runtime in `loadedModelKey`, which today is `"<entry.id>:<soc>"` (`:305`). It becomes
  `"<entry.id>:<soc>:<runtime>"`. Without this, two catalog entries differing only by runtime would
  be considered interchangeably loaded.

`DESKTOP_UNSUPPORTED_MESSAGE` (`:149`) must become conditional: it is correct for a `litert-lm` entry
on desktop and wrong for a `llama-cpp` one, which now works there.

### 6. Downloads and pinning

`scripts/pin-local-models.mjs` learns to pick a GGUF sibling from a Hugging Face repo. v1 constrains
this to **single-file quants** — a repo whose chosen quant is split into
`-00001-of-000N.gguf` parts is rejected at pin time with a clear error rather than silently pinning
the first part. Multi-part support is a downloader change (several URLs, one logical artifact) and is
deliberately out of scope.

Which quant to pin is authored per entry (e.g. `Q4_K_M`), not auto-selected: it is a
quality/size/speed tradeoff that belongs with the other hand-authored metadata in `AUTHORED_MODELS`.

## Version pinning

The spike found that `llama-cpp-2 = "=0.1.144"` does **not** pin `llama-cpp-sys-2`; cargo resolved
0.1.153, and the build failed with 22 errors including
`cannot find function llama_rs_apply_chat_template_oaicompat in crate llama_cpp_sys_2`. That is
precisely the FFI symbol the tool-calling design above depends on.

Both crates are therefore pinned with `=` in `Cargo.toml`, and a comment records that the
`oaicompat` surface is the reason. A future llama.cpp bump is a real integration event for the
tool-calling path — not a routine dependency update — and should be treated as such.

## Build and toolchain

Already handled on this branch (commit `6f53008`):

- `ANDROID_NDK_ROOT` is documented as load-bearing in `scripts/android-env.sh` and asserted by
  `tests/android-versions-consistency.test.ts`. `llama-cpp-sys-2`'s CMake stage reads
  `ANDROID_NDK`/`NDK_ROOT`/`ANDROID_NDK_ROOT` and never falls back to the `NDK_HOME` cargo_mobile2
  sets.
- `minSdk` raised 24 → 28, matching the API level the CMake sub-build actually targets.

Still to do as part of implementation:

- `scripts/setup-android-env.sh` must install **cmake** and **libclang** (bindgen 0.72). Neither is
  installed today; both happened to be present in the spike environment.
- The `Build debug APK` job in `.github/workflows/android-build.yml` does **not** source
  `scripts/android-env.sh` — it relies on `android-actions/setup-android` exporting
  `ANDROID_NDK_ROOT`. That works on GitHub runners but is the same incidental dependency we just
  removed elsewhere; source the script there too.
- Expect **~2.5 min** of cold CMake per ABI. sccache does not cache the CMake sub-build.

**Cost, measured:** +3.14 MiB native (arm64, release, stripped) + 8.9 MiB `libc++_shared.so`. The
+93 MiB debug-APK delta observed in the spike is Rust debug info, not shipped code.

## Testing

Per `AGENTS.md`'s three-layer policy, plus a journey test.

- **Unit (vitest):** `modelRelativePath` per runtime; runtime-aware orphan classification; the
  provider's `loadedModelKey` including runtime; `DESKTOP_UNSUPPORTED_MESSAGE` only for `litert-lm`;
  pin-script GGUF sibling selection including the multi-part rejection.
- **Rust unit (`cargo test`):** `append_only_prefix_len` (the reference implementation's own table is
  a good starting set); the incremental UTF-8 + stop-sequence decoder, including a stop sequence split
  across two token boundaries and a multi-byte codepoint split across two tokens.
- **Playwright E2E:** the Settings list renders both runtimes with correct badges; a `llama-cpp` entry
  does **not** show the desktop-unsupported error.
- **Journey:** pick a llama.cpp model in Settings, send a message in Chat, assert `load_model` was
  called with `runtime: "llama-cpp"` and the `.gguf` path — a Settings-tab action affecting Chat-tab
  behaviour, which `AGENTS.md` requires a journey test for.
- **Android emulator:** required (worker-side + Rust + real Tauri IPC). x86_64 emulators run
  llama.cpp's CPU backend, so this is genuinely testable — provision a small GGUF through the same
  TOFU-sidecar mechanism `ensureLocalLlmModelCached()` already uses.

**Nothing in this spec has been verified at runtime.** The spike proved the build integrates and
packages; it did not run inference. In particular the `oaicompat` streaming parser producing usable
tool calls from a real GGUF is an **assumption**, and it is the assumption most of the tool-calling
value rests on. Task 4 of the plan is where it gets tested, and it should be treated as the
riskiest task rather than a routine one.

## Rollout

No behaviour change for existing users until a `llama-cpp` catalog entry is pinned and downloaded:
every existing entry stays `runtime: "litert-lm"` and takes the unchanged Kotlin path. The APK grows
by ~12 MiB for all users regardless, which is the one unavoidable up-front cost.

The `minSdk` 24 → 28 bump does affect existing users on Android 7.0–8.1, who stop receiving updates.
That was accepted deliberately (see the commit message on `6f53008`) and is independent of whether
this feature ships.
