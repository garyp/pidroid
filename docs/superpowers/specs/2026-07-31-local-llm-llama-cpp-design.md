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
`enableConversationConstrainedDecoding` behaving. llama.cpp infers a model's tool-call syntax from
its own chat template and generates a parser for it, which is the difference between "the agent
sometimes works" and "the agent works".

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
- **Both engines implement one Rust trait**, `LocalLlmEngine`. See "A shared engine interface" below.
- **v1 is text-only, single-file quants, no speculative decoding.** Each exclusion has its own
  reason — see "v1 scope, and why" below; they are not one blanket "keep it small" decision.

## Current state

- `tauri-plugin-local-llm` exposes six commands (`src/lib.rs:56-118`): `load_model`, `generate`,
  `cancel_generation`, `unload_model`, `status`, `get_device_soc`. `mobile.rs` forwards each to the
  Kotlin `LocalLlmPlugin`; `desktop.rs` rejects every one with
  `UNSUPPORTED_PLATFORM: local-llm is Android-only in v1` (`desktop.rs:12`).
- The wire types in `src/models.rs` are runtime-neutral already in the parts that matter: `LlmEvent`
  (`models.rs:83-111`) is `TextDelta | ThinkingDelta | ToolCall | Usage | Done | Error`. That union is
  a near-exact match for what llama.cpp's OpenAI-compatible streaming parser emits, which is why this
  spec does not change it.
- `LiteRtLmEngineHost.kt` (1241 lines) holds the LiteRT-LM engine: a single `Mutex`, one live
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

### 3. A shared engine interface

Both engines implement one Rust trait. The dispatch point is `mobile.rs`/`desktop.rs`, which is
already Rust for both paths — the Kotlin engine is reached through `run_mobile_plugin`, so a Rust
trait can front it without the Kotlin side changing at all.

```rust
/// The contract every on-device engine satisfies. Implemented by
/// `LiteRtLmEngine` (a thin forwarder to the Kotlin plugin, Android only) and
/// `LlamaCppEngine` (Rust-native, every platform).
pub trait LocalLlmEngine: Send + Sync {
    fn load(&mut self, req: &LoadModelRequest) -> Result<LoadModelResponse>;
    fn generate(&self, req: &LocalLlmRequest, on_event: Channel<LlmEvent>) -> Result<()>;
    fn cancel_generation(&self, request_id: &str) -> Result<()>;
    fn unload(&mut self) -> Result<()>;
    fn status(&self) -> Result<StatusResponse>;

    /// Which runtime this is, for `status()` and for the swap check below.
    fn runtime(&self) -> Runtime;

    /// LiteRT-LM-only introspection. Defaulted rather than mandatory: llama.cpp
    /// at the pinned version has no MTP support to report on, and a trait that
    /// forced every engine to answer would push a LiteRT-LM-shaped question
    /// into an engine that has no opinion.
    fn supports_speculative_decoding(&self) -> Option<bool> { None }
}
```

Plugin state holds `Option<Box<dyn LocalLlmEngine>>`. `load_model` parses the requested runtime,
and if it differs from the resident engine's, drops that engine before constructing the new one —
which is how the one-engine-at-a-time invariant below becomes a single enforced code path rather
than a rule repeated at five call sites. Every other command is a straight delegation to the
resident engine, or a "no model loaded" error.

**The refactor this needs on the existing engine is small**: no Kotlin changes, and `mobile.rs`'s
existing `run_mobile_plugin` forwards move into a `LiteRtLmEngine` struct that implements the trait.
Its `unload` and `status` already exist; `runtime()` returns a constant.

Platform asymmetry is handled by construction, not by the trait: on desktop there is no Kotlin, so
`LiteRtLmEngine` is `#[cfg(mobile)]` and the desktop factory returns `UNSUPPORTED_PLATFORM` for
`Runtime::LitertLm` while `Runtime::LlamaCpp` succeeds. The trait itself stays platform-neutral.

`get_device_soc` stays **off** the trait. It answers a question about the device, not about a loaded
engine, and it must work with no engine loaded at all (the download UI calls it at boot to pick a
variant).

### 4. Engine dispatch and the one-engine-at-a-time invariant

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

### 5. The llama.cpp engine (`src-tauri/plugins/tauri-plugin-local-llm/src/llama/`)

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
equivalent of the `EngineTurn` weakness documented at `LiteRtLmEngineHost.kt:753`: the engine's own output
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

So tool-call syntax, reasoning separation, and stop handling are upstream's problem, not ours. Our
job is to map those deltas onto the existing `LlmEvent` union.

#### How llama.cpp actually parses tool calls — and what that means for us

An earlier draft of this spec said llama.cpp ships "per-model-family tool-call grammars and parsers",
implying a fixed list of supported families a model must be on. **That is wrong**, and the
correction changes where the risk sits. Verified by reading the `common/` sources vendored in
`llama-cpp-sys-2` 0.1.146 — the exact copy we would ship, not upstream master:

`common/chat.h`'s format enum is only four values: `CONTENT_ONLY`, `PEG_SIMPLE`, `PEG_NATIVE`,
`PEG_GEMMA4`. The mechanism (`chat-auto-parser-generator.cpp`, `chat-diff-analyzer.cpp`) is a
**differential autoparser**: it renders the model's own Jinja template several times under varied
inputs, diffs the renderings to infer the tool-call syntax, classifies it as
`tool_format::{JSON_NATIVE, TAG_WITH_JSON, TAG_WITH_TAGGED}`, and generates a PEG parser. Only nine
templates need hardcoded special-casing in our pin — `deepseek_v3_2`, `functionary_v3_2`, **`gemma4`**,
`gigachat_v3`, `gpt_oss`, `kimi_k2`, **`lfm2`**, **`lfm2_5`**, `ministral_3`.

Two consequences:

- **"Is my model's tool-call format supported?" is largely not a gating question.** Hermes-style,
  Qwen-style and Llama-3.x-style formats are all handled generically. This is a *better* position
  than the spec originally claimed.
- **The risk moves to template provenance.** The autoparser works from the template embedded in the
  GGUF, so a mangled or hand-edited template breaks tool calling outright rather than degrading. That
  is the reason for the pinning rule in §7.

Note also that llama.cpp's own `docs/function-calling.md` still describes the old per-family handler
table and is stale — read `common/chat.cpp`, not the doc.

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

### 6. Provider changes are small and confined

`local-model-provider.ts` gains exactly two behaviours:

- Pass `runtime: entry.runtime` and `contextSize: entry.contextWindow` to `load_model`.
- Include the runtime in `loadedModelKey`, which today is `"<entry.id>:<soc>"` (`:305`). It becomes
  `"<entry.id>:<soc>:<runtime>"`. Without this, two catalog entries differing only by runtime would
  be considered interchangeably loaded.

`DESKTOP_UNSUPPORTED_MESSAGE` (`:149`) must become conditional: it is correct for a `litert-lm` entry
on desktop and wrong for a `llama-cpp` one, which now works there.

### 7. Downloads and pinning

`scripts/pin-local-models.mjs` learns to pick a GGUF sibling from a Hugging Face repo. v1 constrains
this to **single-file quants** — a repo whose chosen quant is split into
`-00001-of-000N.gguf` parts is rejected at pin time with a clear error rather than silently pinning
the first part. Multi-part support is a downloader change (several URLs, one logical artifact) and is
deliberately out of scope.

Which quant to pin is authored per entry (e.g. `Q4_K_M`), not auto-selected: it is a
quality/size/speed tradeoff that belongs with the other hand-authored metadata in `AUTHORED_MODELS`.

### Which models, and from where

**Evidence quality warning.** Everything in this subsection about *Hugging Face repos* is
second-hand: huggingface.co was blocked from the research environment, so no file listing was opened
directly. Repo names are corroborated across many independent search results; **file sizes and repo
contents are not verified**. Everything about *llama.cpp* below was read from the vendored sources
and is verified. Confirm each repo by hand during the pin run
(`docs/dev/local-llm-emulator-runsheet.md` "Part 0" already exists for exactly this).

**Recommended first two entries:**

1. **Qwen3.5-4B** — the default. Apache 2.0, ~2.5 GB at Q4, and decisively: it has a dedicated
   fixture in llama.cpp's own `tests/test-chat.cpp`, so its tool-call parsing is regression-tested
   upstream rather than merely expected to work.
2. **Gemma 4 E2B (QAT)** — the vendor-blessed alternative. It is the one family in reach with a
   **specialized** parser in our pin (`common_chat_params_init_gemma4`, `COMMON_CHAT_FORMAT_PEG_GEMMA4`)
   rather than an inferred one.

**On Google's `wNa8o8` mobile-optimized Gemma 4 builds: we cannot use them, and do not need to.**
`wNa8o8` (mixed 2/4/8-bit weights, static 8-bit activations) is a **LiteRT-LM format**, published as
`-qat-mobile-ct` / `-qat-mobile-transformers`. It is not GGUF and llama.cpp cannot load it — there is
no trace of it in the vendored converter or `gguf-py/constants.py`. If we want it, it belongs to the
*LiteRT-LM* engine, where it would be a genuinely interesting catalog addition on its own merits.

The good news is that the QAT benefit is available to us anyway: Google reportedly also publishes
**`google/gemma-4-E{2,4}B-it-qat-q4_0-gguf`** — the same QAT training, exported to Q4_0 GGUF. That is
the artifact to pin, not wNa8o8.

One sizing trap: Gemma 4's "E2B" means **2.3B *effective* of 5B total** (Per-Layer Embeddings +
MatFormer — confirmed in the vendored `src/models/gemma4.cpp`, which builds `per_layer_token_embd`
and friends). The GGUF carries the full PLE tables, so E2B is reportedly ~3.1 GB at Q4_K_M, not
2B-sized. **Budget RAM against total, not effective, parameters.**

**Publisher preference:** `unsloth` first, `bartowski` as second source, `google/*-qat-q4_0-gguf`
when we want the vendor's own template. unsloth's template work is credible enough that llama.cpp
vendors two of their corrected templates as reference fixtures (`models/templates/unsloth-*.jinja`).

**Pin by git revision SHA, not by tag or branch.** This is not generic caution: unsloth actively
re-publishes corrected chat templates, and has shipped template changes that *broke* tool calling
before. The quant tensors are stable; the embedded Jinja template is a moving target — and per the
autoparser discussion above, the template is precisely what tool calling is inferred from. A
floating pin means a silent upstream edit can break tool calling on a device with no change on our
side. `scripts/pin-local-models.mjs` should therefore record and request the revision SHA, not
`main`.

**Quality floor: Q4_K_M.** Below that, small models reportedly emit malformed tool calls often
enough to matter. Do not trade quant quality for RAM on a tool-driven agent.

## Version pinning: 0.1.146, and why not the latest

**The newest `llama-cpp-2` cannot do tool calling.** This is the most consequential constraint in
the design, and it is not a preference.

The entire OpenAI-compat layer was **deleted upstream** in commit `fed596a` (2026-06-08,
"remove openai-compatible api functionality"). Verified by inspecting the published crates:

| Version | Released | `src/openai.rs` | Tool calling | `src/speculative.rs` | llama.cpp archs |
|---|---|---|---|---|---|
| 0.1.144 | 2026-04-19 | yes | yes | no | 179 |
| **0.1.146** | **2026-04-30** | **yes** | **yes** | **no** | **179** |
| 0.1.149+ | 2026-06-16 | **gone** | **none** | — | — |
| 0.1.153 (latest) | 2026-07-28 | **gone** | **none** | yes | 187 |

In 0.1.153 there is no `tools_json`, no `parse_tool_calls`, no `ChatParseStateOaicompat` — and the
underlying `llama_rs_*_oaicompat` C shim is gone from `llama-cpp-sys-2` as well, so it cannot be
re-wrapped from the outside either. What survives is `apply_chat_template(&[LlamaChatMessage], bool)`,
which takes role/content pairs only: **there is no way to pass tools into the template at all.**

So "use the latest" would mean giving up the single thing that most justifies preferring llama.cpp
over LiteRT-LM. We pin **`llama-cpp-2 = "=0.1.146"`** — the newest release that still has the API —
and `llama-cpp-sys-2 = "=0.1.146"` alongside it, because the facade does not pin the sys crate and
the skew is a hard compile error (the spike hit exactly this: cargo resolved sys 0.1.153 against
facade 0.1.144, 22 errors, after ~3.5 min of wasted CMake).

### What 0.1.146 costs us

- **8 model architectures**, out of 187. Its vendored llama.cpp already has `GEMMA4`, `QWEN3`,
  `QWEN35`, `QWEN3NEXT`, `SMOLLM3`, `LLAMA4` — every family we would realistically ship on a phone.
  The gap is mostly newer/larger architectures plus `GEMMA4_ASSISTANT`.
- **Speculative decoding.** This is *why* it is out of v1 scope, not an independent choice:
  `src/speculative.rs` and the `llama_rs_mtp_speculative_*` symbols appear only in 0.1.153. Pinning
  for tool calling forfeits them. (The LiteRT-LM engine keeps its own MTP support — that path is
  unaffected.)
- **No upstream security or bug fixes** for the vendored llama.cpp without leaving this API.

### The exit, when we need it

`common/chat.cpp` — the real tool-calling engine (`common_chat_templates_apply`,
`common_chat_parse`) — **is still vendored and compiled** in 0.1.153, behind a new `common` cargo
feature. Only the Rust and C wrappers were deleted. So the escape hatch is to carry our own small
C++ shim over `common_chat_*` in the plugin crate, re-exposing what `fed596a` removed, scoped to
what we need.

That is deliberately **not** v1. Two reasons: it is unverified (whether a downstream crate can link
`common_chat_*` symbols out of `llama-cpp-sys-2`'s build needs its own spike), and it is premature —
we should first learn from a real device whether this tool-calling approach works *at all* before
paying to own it. If Task 4 Step 8 shows tool calls don't work, we never need the shim; if they work
well, owning the shim becomes clearly worth it and we do it as a follow-up with real evidence
behind it.

**Treat 0.1.146 as a deliberate dead-end pin with a known exit, not as a version we will routinely
bump.**

## v1 scope, and why

Three exclusions, three different reasons. None of them is "keep v1 small".

### Text-only (no `mtmd` vision)

This is a **shared-wire-protocol change, not a llama.cpp feature**. `LlmMessage` (`models.rs:40-52`)
has no image slot, and `request-mapping.ts` deliberately drops `ImageContent`, substituting
`ATTACHMENT_OMITTED_MARKER`. Adding vision means changing the wire types both engines speak — and
LiteRT-LM's Kotlin host has no vision support to change *to*, so the two engines would immediately
stop implementing the same interface (§3), which is the opposite of the direction this spec sets.

It also needs a second artifact per model: `mtmd` requires an `mmproj` projector file alongside the
GGUF, which means a catalog entry with two URLs, two hashes, and two download slots — touching
exactly the machinery the variant-coexistence design just stabilised.

Worth doing, worth doing **once, deliberately, for both engines**, and not as a rider on this work.

### Single-file quants only

The downloader plugin maps one URL to one file. A multi-part GGUF
(`model-00001-of-00003.gguf`) is N URLs forming one logical artifact, which needs N hashes, an
all-or-nothing completion rule, `llama_model_load_from_splits` instead of `load_from_file`, and an
orphan sweep that understands partial sets. That is a real feature in the downloader and catalog
layers, and it is orthogonal to whether llama.cpp works at all.

The reason it is an acceptable v1 limitation is that it does not bind at the sizes we target.
Splitting is driven by **Hugging Face's ~50 GB per-file limit** and essentially nothing else; a ≤8B
model at Q4 is 2.5–5 GB, an order of magnitude under it. Splits are a 70B+/MoE convention. The pin
script rejects a split artifact loudly at pin time rather than silently pinning part 1, so the
limitation surfaces as a clear authoring error, never as a corrupt download.

**Two files that are not shards but will sit in the same repo**, and which the pin script must not
mistake for one:

- **`mmproj-*.gguf`** — the vision/audio projector (~1–2 GB). Only needed for multimodal, which is
  out of v1 scope; skip it.
- **`mtp-*.gguf`** — an MTP drafter for speculative decoding (Gemma 4 ships one; the
  `gemma4-assistant` architecture is present in our pinned llama.cpp). Unusable at our pinned crate
  version anyway, per the speculative-decoding note above.

Both are additional *entries* in a repo listing, so "pick the file matching the requested quant"
must be a positive match, not "the only `.gguf` present".

### No speculative decoding

**This one is not a scope choice at all — it is a consequence of the version pin.** `llama-cpp-2`
gained speculative decoding (`src/speculative.rs`, the `llama_rs_mtp_speculative_*` symbols) in
0.1.153, and we are pinned to 0.1.146 to keep tool calling. It is simply not reachable from the
version we can use.

Framing it as "matching where LiteRT-LM started" would have been dishonest. If we later take the
`common_chat_*` shim exit described above and move to a current `llama-cpp-2`, speculative decoding
becomes available in the same step — the two are coupled, and should be evaluated together.

The LiteRT-LM engine's existing MTP support is untouched by any of this.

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
