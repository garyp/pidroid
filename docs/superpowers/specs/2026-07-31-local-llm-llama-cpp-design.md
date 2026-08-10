# llama.cpp as a second local-LLM runtime, alongside LiteRT-LM

**Status:** design (2026-07-31), pending approval.
**Branch:** `claude/llama-cpp-backend-eval-tski0q`.
**Builds on:** [`2026-07-24-local-llm-litert-design.md`](2026-07-24-local-llm-litert-design.md) (the plugin, the `pidroid-local` provider seam, the wire protocol this spec extends), [`2026-07-31-local-model-variant-coexistence-design.md`](2026-07-31-local-model-variant-coexistence-design.md) (the per-variant slot layout this spec adds a dimension to).
**Evidence:** [`../decisions/2026-07-31-llama-cpp-android-build-spike.md`](../decisions/2026-07-31-llama-cpp-android-build-spike.md) — the build-integration spike that established feasibility and cost. Read its §2 and §6 before starting Task 5.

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
| `toolCalling` | Aspirational — depends on the conversion | Real, via a parser llama.cpp infers from the model's own template |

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
`llama-cpp-sys-2` 0.1.146, not upstream master. (Task 4 later moved the pin to **0.1.153**; Task 1
independently confirmed the autoparser and the `PEG_GEMMA4` format are present in *both* vendorings,
so this passage's conclusion is unaffected by the version change.)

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

**The concrete model list is deliberately NOT decided in this spec.** huggingface.co was blocked
from every environment available while writing it, so no repo listing, file size, or quant name was
ever confirmed first-hand. Rather than bake in guesses, the plan carries a dedicated task
(**Task 1: Research and lock the model catalog**) that runs from a network-capable machine and produces the
entries. What follows is the *selection criteria* that task must satisfy — those are verified, from
the vendored llama.cpp sources.

**Target shape: parity with the LiteRT-LM catalog.** Today that is `qwen3-0.6b`, `qwen3-8b`,
`gemma-4-e2b-it`, `gemma-4-e4b-it`. The GGUF catalog should cover the same ground — one small and
one larger Qwen, plus Gemma 4 E2B and E4B — with the Qwen entries moved to **Qwen3.5 or Qwen3.6** at
comparable sizes rather than reproducing Qwen3. Our pinned llama.cpp already has `LLM_ARCH_QWEN35`,
so a 3.5 model loads; a 3.6 would need its architecture confirmed present before being chosen.

**Selection constraints** (all verified against the vendored sources):

- **Q4_K_M is the quality floor.** Below it, small models emit malformed tool calls often enough to
  matter on a tool-driven agent. Do not trade quant quality for RAM.
- **Prefer models with a fixture in llama.cpp's own `tests/test-chat.cpp`** — that makes their
  tool-call parsing regression-tested upstream rather than merely expected to work. Qwen3.5-4B and
  `google-gemma-4-31B-it` both have one.
- **Gemma 4 has a *specialized* parser** in our vendored copy (`common_chat_params_init_gemma4`,
  `COMMON_CHAT_FORMAT_PEG_GEMMA4`) rather than an inferred one — a point in its favour.
- **Sizing trap:** Gemma 4's "E2B" is **2.3B effective of 5B total** (Per-Layer Embeddings +
  MatFormer; confirmed in the vendored `src/models/gemma4.cpp`, which builds `per_layer_token_embd`
  and friends). The GGUF carries the full PLE tables, so budget RAM against **total**, not effective,
  parameters.
- **Publisher order:** `unsloth` first, `bartowski` second, the vendor's own QAT GGUF when we want
  its template. unsloth's template work is credible enough that llama.cpp vendors two of their
  corrected templates as reference fixtures (`models/templates/unsloth-*.jinja`).
- **Pin by git revision SHA, never a branch.** Tool calling is inferred from the template embedded in
  the GGUF (see the autoparser discussion above), publishers re-publish corrected templates in place,
  and unsloth has shipped template changes that *broke* tool calling. A floating pin lets an upstream
  edit break tool calls on a device with no change on our side.

### `wNa8o8`: a quantization recipe, not a container format

**Correction to an earlier draft**, which called wNa8o8 "a LiteRT-LM format" and concluded llama.cpp
could never use it. That overstated what was actually verified.

What *is* verified, first-hand: the string `wna8o8` appears nowhere in the vendored llama.cpp
converter or `gguf-py/constants.py`. That proves there is **no GGUF tensor type by that name** — it
does not prove a wNa8o8-trained checkpoint cannot be converted.

The accurate framing: **wNa8o8 describes a quantization scheme** — N-bit weights with 8-bit
activations (and 8-bit outputs) — i.e. a property of how the model was trained and exported, likely
recorded only in the model card or config. It is orthogonal to the container. The relevant question
is therefore not "is wNa8o8 a GGUF format" but:

1. **What container is the artifact published in?** If it is a `.litertlm`, it is for the LiteRT-LM
   engine. If it is compressed-tensors or safetensors (Google's `-qat-mobile-ct` naming suggests
   compressed-tensors), it is a checkpoint that a converter could in principle read.
2. **How much of the scheme survives a GGUF conversion?** This is the real limit. GGUF quantization
   is **weight-only** — `Q4_K_M` and friends quantize tensors, and activations are computed in
   f16/f32. There is no static-activation-quantization concept in GGUF at all. So the `wN` half has a
   rough GGUF analogue; the `a8o8` half simply has nowhere to go. A wNa8o8 checkpoint converted to
   GGUF is a *weight-quantized* model that has lost the activation half of the recipe — which may
   still be a fine model, but it is not "wNa8o8 on llama.cpp".

**So the honest answer is: it depends on the published artifact, and we have not checked.** Task 1
resolves it, and should consider both outcomes:

- Artifact is `.litertlm` → a **`runtime: "litert-lm"` catalog entry**, potentially a very good one,
  since a mobile-QAT Gemma 4 is exactly what that engine exists for. Propose it there rather than
  discarding it.
- Artifact is a convertible checkpoint → evaluate whether a GGUF derived from it beats the ordinary
  community quants. Do not assume it does; QAT checkpoints naively converted are reported to
  underperform plain PTQ, so prefer a pre-converted QAT GGUF (e.g. a `-qat-q4_0-gguf` export) over
  rolling our own.

This applies regardless of **who** publishes it — Google or unsloth. The publisher does not change
which container it is in or what GGUF can represent.

## Version pinning: 0.1.153 plus our own shim

> **RESOLVED by Task 4 (2026-08-01) — this section originally concluded "pin `=0.1.146`", and that
> conclusion has been overturned.** The shim spike this section calls for succeeded, so we take the
> **current** crates (`llama-cpp-2 = "=0.1.153"`, `llama-cpp-sys-2 = "=0.1.153"`) plus our own
> `extern "C"` shim over `common_chat_*`. The original reasoning is preserved below, corrected
> in place, so that nobody re-litigates the `0.1.146` pin. Full evidence:
> [`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md).

**The newest `llama-cpp-2` cannot do tool calling *through its own API*.** That much is confirmed
first-hand and is the most consequential constraint in the design. What this section originally got
wrong is the inference drawn from it — that the API being absent from the *crate* meant the
capability was out of reach. The C++ that does the work is still vendored, still compiled, and (as
Task 4 proved) still linkable from a downstream crate.

The entire OpenAI-compat layer was **deleted upstream** in commit `fed596a` (2026-06-08,
"remove openai-compatible api functionality"). Verified by inspecting the published crates:

| Version | Released | `src/openai.rs` | Tool calling | `src/speculative.rs` | llama.cpp archs |
|---|---|---|---|---|---|
| 0.1.144 | 2026-04-19 | yes | yes | no | 179 |
| **0.1.146** | **2026-04-30** | **yes** | **yes** | **no** | **179** |
| 0.1.149+ | 2026-06-16 | **gone** | **none** | — | — |
| 0.1.153 (latest) | 2026-07-28 | **gone** | **none** | yes | 187 |

In 0.1.153 there is no `tools_json`, no `parse_tool_calls`, no `ChatParseStateOaicompat` — and the
underlying `llama_rs_*_oaicompat` C shim is gone from `llama-cpp-sys-2` as well, so *that* FFI
cannot be re-wrapped from the outside. What survives is
`apply_chat_template(&[LlamaChatMessage], bool)`, which takes role/content pairs only: **there is no
way to pass tools into the template at all.** (Task 4 note: this remains exactly true of the
crate's own FFI. What it does *not* imply — and an earlier reading of this paragraph did imply — is
that the capability is unreachable. We bind the underlying C++ `common_chat_*` symbols directly,
bypassing `llama_rs_*_oaicompat` entirely.)

So "use the latest **and nothing else**" would mean giving up the single thing that most justifies
preferring llama.cpp over LiteRT-LM. This section originally concluded from that: pin
`llama-cpp-2 = "=0.1.146"`, the newest release that still has the API.

**Task 4 overturned that conclusion.** We pin **`llama-cpp-2 = "=0.1.153"`** and
**`llama-cpp-sys-2 = "=0.1.153"`** and supply the missing FFI ourselves — see "The shim exit"
below, which is no longer speculative. What survives unchanged from the original reasoning is *why
both crates must be pinned*: the facade does not pin the sys crate and the skew is a hard compile
error (the build spike hit exactly this: cargo resolved sys 0.1.153 against facade 0.1.144, 22
errors, after ~3.5 min of wasted CMake). Task 4 added a second, independent reason — the shim's
`build.rs` locates the vendored `common/chat.h` by a version-literal registry path, because
`llama-cpp-sys-2` emits no `cargo:include=`.

### What 0.1.146 would have cost us — the rejected option

> Retained as the record of why `=0.1.146` is **rejected**, not as a description of what we ship.
> The third item was discovered by Task 4 and is the decisive one; it was not known when this list
> was first written.

- **8 model architectures**, out of 187. Its vendored llama.cpp already has `GEMMA4`, `QWEN3`,
  `QWEN35`, `QWEN3NEXT`, `SMOLLM3`, `LLAMA4` — every family we would realistically ship on a phone.
  The gap is mostly newer/larger architectures plus `GEMMA4_ASSISTANT`.
- **Speculative decoding.** This is *why* it is out of v1 scope, not an independent choice:
  `src/speculative.rs` and the `llama_rs_mtp_speculative_*` symbols appear only in 0.1.153. Pinning
  for tool calling forfeits them. (The LiteRT-LM engine keeps its own MTP support — that path is
  unaffected.)
- **No upstream security or bug fixes** for the vendored llama.cpp without leaving this API.
- **No KV/prefix reuse for Qwen3.5 — the decisive cost, found by Task 4.** `n_rs_seq` and
  `llm_arch_supports_rs_rollback()` (recurrent-state rollback, true for exactly `QWEN35`/`QWEN35MOE`)
  exist **only** in 0.1.153; the string `n_rs_seq` appears 0 times in 0.1.146's entire tree. Qwen3.5
  is a hybrid recurrent architecture, and in 0.1.146 `llama_memory_recurrent::seq_rm` returns
  `false` for *any* partial truncation, with `llama_memory_hybrid::seq_rm` propagating the failure.
  So the `llama_memory_seq_rm(mem, seq, keep, -1)` that prefix reuse depends on cannot succeed for
  `keep > 0`: every turn reprocesses the whole prompt. Two of the five models the catalog locks are
  Qwen3.5, which makes this a correctness gap in a shipped feature, not a missed optimisation.

### Is there a replacement API in the newer versions?

**No — and Task 4 established that it is not coming, either.** The technical survey below was
confirmed first-hand against the extracted 0.1.153 crates; what it lacked was the forward-looking
half:

- **The crate maintainers were asked to restore the API, and declined.** PR #1048, "feat:
  reintroduce api for tool use templating" (opened 2026-06-17), was **closed unmerged** on
  2026-06-22. Both maintainers argued the same line: llama-cpp-rs should be "dead simple, very
  close to raw bindings", and chat templating / tool-call parsing "is best done in rust, outside of
  llama.cpp".
- **Upstream llama.cpp has not re-exposed a C entry point either.** At master, `common/chat.h` has
  no `extern "C"` and traffics in `std::string`/`std::vector`/`std::unique_ptr`; the only
  chat-related C API in `include/llama.h` is still `llama_chat_apply_template`, taking
  role/content `llama_chat_message` pairs. Wrapping *that* would be strictly better than owning a
  shim — but it does not exist, so the option is void.

The practical consequence is that **the FFI is ours to maintain in either version**, which removes
the main argument for the frozen pin. What 0.1.153 still exposes natively:

- `json_schema_to_grammar(schema_json) -> String` (`lib.rs:328`) — a tool's JSON schema to GBNF.
- `LlamaSampler::grammar` / `grammar_lazy` / `grammar_lazy_patterns` — unchanged.
- `apply_chat_template(&[LlamaChatMessage], add_ass)` — **role/content pairs only.**

What has no replacement:

- **Rendering the template *with tools*.** There is no way to pass a tool list into the template. We
  would have to render the model's Jinja ourselves (e.g. the `minijinja` crate) from
  `model.chat_template()`, accepting fidelity risk against the C++ minja that llama.cpp uses.
- **Turning generated text back into structured tool calls.** No parser, and no trigger patterns to
  drive the lazy grammar with.

Two further APIs are present that an earlier draft missed, and both narrow what a shim would need to
cover:

- **`llguidance_sampler`** (behind the `llguidance` feature, present in *both* 0.1.146 and 0.1.153) —
  a pure-Rust constrained-decoding sampler built on the `llguidance`/`toktrie` crates, enforcing
  **JSON Schema, regex, or Lark** grammars directly. This is arguably a *better* constraint mechanism
  than GBNF for our purposes: a tool's parameter schema is already JSON Schema, so it can be enforced
  without a grammar-conversion step. Note the documented cost — building the `TokEnv` walks the whole
  vocabulary (hundreds of ms), so it must be built once per model and reused, never per request.
- **`gguf` module** — a metadata reader (`from_file`, `find_key`, `val_str`). Lets us read the chat
  template and arbitrary KV out of the file ourselves.

So constrained decoding is *well* served natively. What has no replacement is still
templating-with-tools and output parsing.

That leaves a third option worth naming, beyond "pin 0.1.146" and "write a C++ shim":

**(c) Rust-native**: render the template with the `minijinja` crate, constrain with `llguidance`
against the tool schema, and parse tool calls ourselves. No C++ FFI at all. Its weak points are
template fidelity (minijinja vs the C++ minja llama.cpp uses) and, decisively, **parsing**: we would
still need to know each model family's tool-call convention, which is exactly the knowledge the
autoparser derives automatically. That makes (c) worse than the shim for the same reason
reimplementing the autoparser is: the hard part is not constraint, it is knowing the convention.

Ranking, for Task 4: **shim > pin 0.1.146 > Rust-native**. But adopt `llguidance` for the constraint
half regardless of which path wins — it is available in both versions and is a cleaner fit than
`json_schema_to_grammar` + GBNF.

> **Task 4 outcome:** the ranking is **preserved**, and the gap between first and second place is
> much wider than this section assumed — see the Qwen3.5 item added above. `llguidance` is adopted
> as directed. Worth recording for honesty: the crate maintainers argue for option (c), and claim
> minijinja outperforms llama.cpp's jinja and llguidance outperforms GBNF. Those are performance
> arguments; ours is a correctness/coverage one (knowing each family's tool-call convention), and
> it is the binding constraint for a tool-driven agent.

### The shim exit — better than it first appears

`common/chat.cpp`, `chat-auto-parser-*.cpp` and `chat-diff-analyzer.cpp` are **still vendored and
still compiled** in 0.1.153, behind a `common` cargo feature that is **on by default** in both
`llama-cpp-sys-2` and `llama-cpp-2`. The C++ engine is in the build; only the FFI wrapper exposing
it to Rust was deleted.

**Correction (Task 4): the removal was deliberate, not collateral.** This paragraph originally read
"The removal itself reads as collateral rather than deprecation … no stated rationale or
replacement. It looks like dropping an example OpenAI server, with the wrapper going along with it
— not a judgement that the API was wrong." That is factually wrong. `fed596a` (22 files, −4281
lines) is the squash of **PR #1037**, whose body argues the removal at length as deliberate scope
reduction — "It's far simpler to maintain going forward, it fits better with the scope of this
project (to be direct low-level bindings of the libllama.a API)" — and names the proximate trigger:
upstream llama.cpp moved `common_chat_msg_diff_to_json_oaicompat()` out of `common` and into
`server`, so the crate could no longer link it without building llama-server.

The correction does **not** change the decision; it changes the reason. It removes a bad reason for
taking the shim ("they'll probably bring it back, so don't strand ourselves") and replaces it with
the real one: **nobody upstream will maintain this for us in either version**, so the maintenance
burden is identical whether we pin or not — and pinning adds a frozen llama.cpp on top of it. It
also has one direct consequence for the shim itself: `common_chat_msg_diff_to_json_oaicompat` is
gone from `common`, so we must serialize `common_chat_msg_diff` ourselves.

That makes carrying **our own `extern "C"` shim over `common_chat_*`** a more attractive option than
a dead-end pin: we would be re-adding roughly what `fed596a` deleted, scoped to the three or four
entry points we need, in our own repo where we control it — while tracking current llama.cpp.

**This was unverified in one specific way** — whether a downstream crate's `cc`-compiled shim can
link `common_chat_*` symbols out of `llama-cpp-sys-2`'s build — and the plan ran it as **Task 4**
before any engine code was written, precisely so we would not be committed to a frozen dependency by
default.

**Task 4 result: it links. On both targets.** Host (`x86_64-unknown-linux-gnu`) and
`aarch64-linux-android`, in both a bin and a release cdylib. The host build additionally *ran* the
full round trip — `common_chat_templates_init` → `common_chat_templates_apply` with a real tool in
`inputs.tools` → `common_chat_parse` — so this is verified at runtime, not merely at link. The
aarch64 binary resolved 1254 `common_chat_*` symbols out of `libllama-common.a`. Output and symbol
dumps: [`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md) §2.

**Decision, per that rule:** take current `llama-cpp-2` (`=0.1.153`) plus our shim — better
llama.cpp, ongoing upgrades, `n_rs_seq` rollback (without which Qwen3.5 prefix reuse is impossible),
and speculative decoding becomes reachable later (still out of v1 scope — do not implement). The
engine code above is unchanged; only how we obtain the template/parse calls differs. Shim surface
sketch and size estimate: decision doc §5.3; five binding implementation traps: §7.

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
  `gemma4-assistant` architecture is present in our pinned llama.cpp). Out of v1 scope regardless,
  per the speculative-decoding note below.

Both are additional *entries* in a repo listing, so "pick the file matching the requested quant"
must be a positive match, not "the only `.gguf` present".

### No speculative decoding

**This was framed as a consequence of the version decision** (Task 4), not an independent scope
choice: `llama-cpp-2` gained it (`src/speculative.rs`, `llama_rs_mtp_speculative_*`) in 0.1.153 and
it is absent from 0.1.146, so the then-assumed `=0.1.146` pin forfeited it.

**Task 4 outcome: the constraint is gone, the exclusion stands.** We now pin `=0.1.153`, which has
`src/speculative.rs`, so speculative decoding is *reachable*. It remains **out of v1 scope** — as a
deliberate choice now rather than a forced one. Do not implement it in this plan.

**Correction to an earlier draft of this spec.** That draft claimed speculative decoding needs a
second GGUF per entry, and therefore shared the multi-artifact-catalog prerequisite with `mtmd`
vision. **That is wrong**, and the correction makes it substantially cheaper than described.
Verified in the vendored sources:

- MTP weights live **inside the main GGUF** as per-block `blk.%d.nextn.*` tensors
  (`llama-arch.cpp:457-464`), with a `%s.nextn_predict_layers` metadata key saying how many blocks
  carry them.
- `MtpSpeculative::new(target_context: LlamaContext<'model>, draft_context: LlamaContext<'model>, …)`
  takes both contexts with the **same `'model` lifetime** — both borrow one `LlamaModel`. It is
  same-model MTP: one file, two contexts.

So for a model with bundled NextN tensors there is **no second artifact and no download change at
all**. What remains:

1. **A second context in memory.** Real on a phone, but a RAM question, not a catalog one.
2. **Two-sided KV rollback.** Our six-line `append_only_prefix_len` assumes one context's
   `cached_tokens`; `speculative.rs` exposes `draft_context_mut()` "for cache rollback operations"
   precisely because callers must keep both in sync. This is the genuine engine complication.
3. **A catalog flag** for which entries carry an MTP head — one boolean, not a second URL and hash.

The sequence-0-only constraint `MtpSpeculative` documents is already satisfied — our decode loop
uses sequence 0 throughout.

**Gemma 4 is the exception, and it does not fit this API.** `gemma4-assistant` is a *separate
architecture* (`LLM_ARCH_GEMMA4_ASSISTANT`, `llama-arch.cpp:60`), so its drafter is a separate model
file — which is classic draft-model speculative decoding, not the same-model MTP `MtpSpeculative`
implements. Any Gemma 4 drafter GGUF is therefore **not** consumable through this path.

Net: on a newer crate, speculative decoding for a bundled-MTP model is a decode-loop feature only.
It stays out of v1 because of the version pin and the KV-rollback complexity, **not** because of
catalog work. It is a considerably better follow-up candidate than the earlier draft implied.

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

**Yes, keep SmolLM2-135M as the test model — a GGUF of it should work.** The emulator suite already
uses `litert-community/SmolLM2-135M-Instruct` (~100–140 MB) for the LiteRT-LM path, and staying on
the same model family for the llama.cpp path keeps the two specs comparable and the download small.
SmolLM2 converts to GGUF under the ordinary `llama` architecture, which is obviously present in our
vendored copy, so **architecture support is not in question**. At Q8_0 a 135M model is roughly
140 MB — comparable to the existing artifact, so no change to the provisioning budget.

Two caveats carried over from the existing spec, both already documented for the LiteRT-LM path:

- **SmolLM2 is not tool-tuned.** Its tool-call sub-checks exercise the documented capability-gap
  path, not a plumbing failure. Any *real* tool-calling verification needs a tool-tuned model — which
  is why Task 6 Step 8's on-device check calls for one explicitly rather than relying on the emulator
  spec.
- **The specific repo is unconfirmed.** huggingface.co was blocked while writing this, so the exact
  GGUF repo/filename must be resolved at provisioning time — which the TOFU sidecar mechanism already
  does by design (it discovers the filename from the HF API and records a hash on first download).

**Nothing in this spec has been verified at runtime.** The spike proved the build integrates and
packages; it did not run inference. In particular the `oaicompat` streaming parser producing usable
tool calls from a real GGUF is an **assumption**, and it is the assumption most of the tool-calling
value rests on. Task 6 of the plan is where it gets tested, and it should be treated as the
riskiest task rather than a routine one.

## Rollout

No behaviour change for existing users until a `llama-cpp` catalog entry is pinned and downloaded:
every existing entry stays `runtime: "litert-lm"` and takes the unchanged Kotlin path. The APK grows
by ~12 MiB for all users regardless, which is the one unavoidable up-front cost.

The `minSdk` 24 → 28 bump does affect existing users on Android 7.0–8.1, who stop receiving updates.
That was accepted deliberately (see the commit message on `6f53008`) and is independent of whether
this feature ships.
