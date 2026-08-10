// Static catalog of downloadable on-device LiteRT-LM models. Shared by both
// bundles (UI Settings section, Task 9; the agent-worker `pidroid-local`
// provider, Task 8) — see @pidroid/widgets-style rule in AGENTS.md: this
// module must stay dependency-free plain data/functions, no Tauri imports,
// so either bundle can pull it in.
//
// ADAPTATION (2026-07-24, agreed with plan owner): huggingface.co is
// proxy-blocked in the implementation sandbox, so the exact download
// filename/size/sha256 for each model could not be queried from the HF API
// at authoring time. Those three fields plus the resolvable download `url`
// are therefore split out of this file into `catalog-data.json`, which ships
// with every entry `pinned: false` and its network fields `null` — an
// honest "not yet verified" state, never a fabricated hash. Run
// `npm run pin-local-models` from a network-capable machine to fill it in
// (see scripts/pin-local-models.mjs); the JSON file gets committed with the
// real values afterward. Everything below in `AUTHORED_MODELS` (repo id,
// display name, tool-calling support, backend hints, context window) is
// stable metadata about the upstream model family/conversion and does not
// require querying HF, so it's authored directly here.
//
// Source for the backend-hint column (GPU→CPU, no NPU — these are community
// conversions, not the TPU-optimized flagship build):
// docs/superpowers/specs/2026-07-24-local-llm-litert-design.md's model table.
// The TPU-optimized, HF-gated Gemma 4 Pixel-10 artifact (spec §Validation
// item 3) is intentionally omitted: its exact HF location could not be
// confirmed from this sandbox either, and the spec's own fallback for that
// case is to ship without it. Task 12 records this in the spec's validation
// log.

import catalogData from "./catalog-data.json";

/** Acceleration backends LiteRT-LM can run a given model artifact on. */
export type LocalLlmBackend = "npu" | "gpu" | "cpu";

/** Which on-device engine executes a given catalog entry's artifact.
 *
 * This is a catalog property, NOT a global setting and NOT sniffed from the
 * file: the runtime decides the artifact FILENAME, so it must be known before
 * the download exists. It also scopes the meaning of `backends`,
 * `contextWindow`, `thinking` and `toolCalling` — see
 * docs/superpowers/specs/2026-07-31-local-llm-llama-cpp-design.md
 * ("Why not a global setting"). */
export type LocalLlmRuntime = "litert-lm" | "llama-cpp";

/** Final path segment for a runtime's artifact. The `llama-cpp` engine
 * additionally asserts the file's magic bytes match the declared runtime at
 * load time, so a mis-authored `llama-cpp` entry fails loudly rather than
 * confusingly downstream. The `litert-lm` engine (Kotlin) has no equivalent
 * check — a mis-authored `litert-lm` entry fails inside LiteRT-LM itself. */
export function artifactFileName(runtime: LocalLlmRuntime): string {
  return runtime === "llama-cpp" ? "model.gguf" : "model.litertlm";
}

export interface LocalModelVariant {
  vendor: "google" | "qualcomm" | "mediatek" | "intel";
  soc: string; // normalized, e.g. "google-tensor-g5", "qualcomm-sm8750"
  /** Which on-device engine executes this variant's artifact. See
   * `LocalLlmRuntime`. */
  runtime: LocalLlmRuntime;
  backends: LocalLlmBackend[];
  url: string | null;
  fileName: string | null;
  sizeBytes: number | null;
  sha256: string | null;
  pinned: boolean;
  /** Hugging Face revision SHA the download URL is pinned against, for a
   * `runtime: "llama-cpp"` variant. `null`/absent for `litert-lm`, whose
   * `url` resolves against `main` (see `scripts/pin-local-models.mjs`'s
   * `buildPinnedRecord` vs `buildGgufPinnedRecord`). Optional so every
   * existing `litert-lm` variant fixture stays valid unchanged — this field
   * is dormant until a `llama-cpp` variant actually ships. */
  revision?: string | null;
}

/**
 * One entry in the static local-model catalog.
 *
 * The four network-derived fields (`url`, `fileName`, `sizeBytes`, `sha256`)
 * are nullable and gated by `pinned`: they are only guaranteed non-null when
 * `pinned` is `true`. Use the `isPinned` type guard rather than checking
 * `pinned` alone so TypeScript narrows all four fields together. Consumers
 * that need a concrete download URL/path (Settings download UI, the
 * provider's `loadModel` call) MUST handle the unpinned case explicitly —
 * see Task 9 ("not-downloadable" state) and Task 8 (registers the model
 * regardless; `generate`/`loadModel` fails with a readable error if the
 * backing file is absent, same as an unpinned-but-registered entry with no
 * file on disk).
 */
export interface LocalModelEntry {
  /** Stable catalog id, e.g. "qwen3-0.6b". Used as the on-disk folder name
   * under `downloads/models/<id>/` (see `modelRelativePath`) and as the
   * provider's registered model id. */
  id: string;
  /** Display name shown in the Settings download UI and model picker. */
  name: string;
  /** Hugging Face repo id the model is converted/published under, e.g.
   * "litert-community/Qwen3-0.6B". Used by `scripts/pin-local-models.mjs`
   * to know what to query; also useful for a "view on Hugging Face" link. */
  hfRepo: string;
  /** Which on-device engine executes this entry's artifact. See
   * `LocalLlmRuntime`. */
  runtime: LocalLlmRuntime;
  /** Direct `.litertlm` download URL. `null` until pinned. */
  url: string | null;
  /** Final path segment under `downloads/models/<id>/`. `null` until pinned. */
  fileName: string | null;
  /** Download size in bytes. `null` until pinned. */
  sizeBytes: number | null;
  /** Lowercase 64-hex sha256 of the file. `null` until pinned. */
  sha256: string | null;
  /** Whether the four network-derived fields above have been verified
   * against the real Hugging Face API (see `isPinned`). */
  pinned: boolean;
  /** Hugging Face revision SHA `url` is pinned against, for a
   * `runtime: "llama-cpp"` entry — see `LocalModelVariant.revision`'s doc
   * comment for why this is a SHA and not a branch, and why the field is
   * optional/dormant for `litert-lm`. */
  revision?: string | null;
  /** Whether downloading this model requires a Hugging Face access token
   * (gated repo). Drives the Settings token-input row (Task 9). */
  requiresHfToken: boolean;
  /** Whether this model/conversion supports pi-ai-shaped tool calling. */
  toolCalling: boolean;
  /**
   * Whether this model produces a thinking block whose presence is gated by
   * the `enable_thinking` prompt-template variable (LiteRT-LM `extraContext`).
   *
   * Drives two things: the registered model's pi-ai `reasoning` flag — which
   * gates `getSupportedThinkingLevels`, so a `false` here clamps the session's
   * thinking level to "off" and makes the Settings control inert — and whether
   * `local-model-provider` bothers sending `enableThinking` at all.
   *
   * Set `false` for any model whose template does not read the variable — a
   * `true` there would advertise a control that silently does nothing.
   *
   * Note this says nothing about which DELIMITERS the model wraps its
   * thinking in; that is `response-text-scanner.ts`'s concern, and the two
   * can disagree (see the Gemma entry below).
   */
  thinking: boolean;
  /** Acceleration backends this artifact is expected to run on, in the
   * order LiteRT-LM's automatic fallback would try them (NPU → GPU → CPU).
   * Always non-empty; every catalog entry that can run at all includes
   * "cpu" as the guaranteed fallback. */
  backends: LocalLlmBackend[];
  /** Model's native context window, in tokens. */
  contextWindow: number;
  /** GGUF quantization tier this entry pins, e.g. "Q4_K_M". Present only on
   * a `runtime: "llama-cpp"` entry — see `AuthoredModelEntry.quant`, which is
   * where it is authored and where the rationale lives. Declared here because
   * `buildCatalog` spreads the authored record wholesale, so the field is
   * genuinely present on the shipped object; nothing reads it at runtime
   * today (`scripts/pin-local-models.mjs` takes its own copy from
   * `CATALOG_REPOS`), but a type that omitted it would be lying about the
   * value's shape. */
  quant?: string;
  /** Optional per-SoC model variants. */
  variants?: LocalModelVariant[];
}

/** The subset of `catalog-data.json`'s shape needed to merge network-derived
 * fields onto an authored entry. Kept structurally identical to the JSON
 * file's per-id record so `catalogData` (imported below) can be used as-is. */
interface CatalogDataEntry {
  pinned: boolean;
  url: string | null;
  fileName: string | null;
  sizeBytes: number | null;
  sha256: string | null;
  /** See `LocalModelEntry.revision`'s doc comment. Optional/dormant for the
   * `litert-lm` entries this file ships today. */
  revision?: string | null;
  variants?: LocalModelVariant[];
}

type CatalogData = Record<string, CatalogDataEntry>;

const UNPINNED_DATA: CatalogDataEntry = {
  pinned: false,
  url: null,
  fileName: null,
  sizeBytes: null,
  sha256: null,
};

/** Stable, hand-authored per-model metadata — everything that does NOT
 * require querying the Hugging Face API. See the module doc comment above
 * for why this is safe to author directly and what's deliberately omitted. */
interface AuthoredModelEntry {
  id: string;
  name: string;
  hfRepo: string;
  runtime: LocalLlmRuntime;
  requiresHfToken: boolean;
  toolCalling: boolean;
  thinking: boolean;
  backends: LocalLlmBackend[];
  contextWindow: number;
  /** GGUF quantization to pin, e.g. "Q4_K_M" — authored, not auto-selected:
   * it is a quality/size/speed tradeoff (see
   * `scripts/pin-local-models.mjs`'s `selectGgufSibling`). Q4_K_M is the
   * quality floor; below it, small models emit malformed tool calls often
   * enough to matter on a tool-driven agent. Only meaningful for a
   * `runtime: "llama-cpp"` entry — optional so every existing `litert-lm`
   * entry stays valid unchanged. */
  quant?: string;
}

// contextWindow: 32768 on the three LITERT-LM entries below is a documented
// PLACEHOLDER, not independently verified per repo — it's Qwen3's published
// native context length, reused for the Gemma entry too since no
// repo-specific figure was available without querying huggingface.co (this
// sandbox is proxy-blocked; see the module doc comment above). It's a
// display/registration value only (Task 8/9), not load-bearing for
// correctness, but the pin-run session (docs/dev/local-llm-emulator-runsheet.md
// "Part 0") should cross-check each repo's actual model card on
// huggingface.co and correct this field by hand if it's wrong — the
// `npm run pin-local-models` script does NOT touch this field, only the four
// network-derived ones in catalog-data.json.
//
// The same 32768 on the four LLAMA-CPP entries is NOT a placeholder and is
// load-bearing: `local-model-provider.ts` passes `contextSize:
// entry.contextWindow` into `plugin:local-llm|load_model` for a llama-cpp
// slot, which becomes llama.cpp's `n_ctx` — so the number the app advertises
// and the KV cache it actually opens are the same number by construction.
// See docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §8
// ("register what we actually open, not what the model claims"): the models'
// own advertised windows (262144 for Qwen3.5, 131072 for Gemma 4) would
// allocate a KV cache far past a phone's whole RAM budget. 32768 is a
// recommendation from that document, not an on-device measurement — see
// docs/architecture/local-llm.md's "What remains unverified".
export const AUTHORED_MODELS: readonly AuthoredModelEntry[] = [
  {
    id: "qwen3-0.6b",
    name: "Qwen3 0.6B",
    // Our own jinja-preserving conversion (use_jinja_template=True), not the
    // stock litert-community/Qwen3-0.6B: that upstream artifact ships a
    // stripped chat template, so enable_thinking and structured tool-calling
    // are silently inert (see docs/architecture/local-llm.md and
    // scripts/model-conversion/). Regenerate with
    // scripts/model-conversion/regenerate-model.sh.
    hfRepo: "gbpeck/Qwen3-0.6B-litertlm-jinja",
    runtime: "litert-lm",
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["gpu", "cpu"],
    // The artifact is built with cache_length=8192, so the on-device KV cache
    // holds at most 8192 tokens (prompt + output) regardless of Qwen3's 40k
    // native window — this MUST match, or the app over-promises context the
    // engine can't hold, and the coding-agent system prompt overflows it. 2048
    // was too small (the ~2700-token system prompt alone exceeded it → every
    // turn errored with "Input token ids are too long ... >= 2048"); the stock
    // litert-community build shipped 4096. 8192 is sized for a 16 GB Pixel 10
    // Pro: the KV cache is fp32 (~224 KiB/token → ~1.75 GiB at 8192; LiteRT-LM
    // has no int8 cache and no runtime dtype knob, and export_hf's fp16 path
    // fails to convert Qwen3, so cache_length is the only lever). See
    // scripts/model-conversion/ and docs/architecture/local-llm.md.
    contextWindow: 8192,
  },
  {
    id: "qwen3-8b",
    name: "Qwen3 8B",
    hfRepo: "litert-community/Qwen3-8B",
    runtime: "litert-lm",
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["gpu", "cpu"],
    contextWindow: 32768, // placeholder — verify against the HF model card, see comment above
  },
  {
    id: "gemma-4-e2b-it",
    name: "Gemma 4 E2B (instruction-tuned)",
    hfRepo: "litert-community/gemma-4-E2B-it-litert-lm",
    runtime: "litert-lm",
    requiresHfToken: false,
    toolCalling: true,
    // Gemma 4 is a thinking model and reasons by DEFAULT (Google's "Thinking
    // mode in Gemma" docs; `enable_thinking` is the documented off switch,
    // passed as a chat-template kwarg the same way Qwen3's is).
    //
    // CAVEAT, unverified on device: Gemma 4 is documented as delimiting its
    // thinking with `<|channel>thought . <channel|>` rather than `<think>`.
    // `response-text-scanner.ts` only knows the `<think>`/`<thinking>`
    // families, so if this conversion's template emits the channel form the
    // thinking will render as ordinary answer text - the exact bug the
    // scanner fixes for Qwen3. Confirm the delimiters against a real
    // generation and add the pair to THINKING_OPEN/CLOSE_MARKERS if they
    // differ.
    thinking: true,
    backends: ["gpu", "cpu"],
    contextWindow: 32768, // placeholder — verify against the HF model card, see comment above
  },
  {
    id: "gemma-4-e4b-it",
    name: "Gemma 4 E4B (instruction-tuned)",
    hfRepo: "litert-community/gemma-4-E4B-it-litert-lm",
    runtime: "litert-lm",
    requiresHfToken: false,
    toolCalling: true,
    // Same family as the E2B entry above — see its comment for the
    // reasons-by-default behaviour and the delimiter caveat.
    thinking: true,
    backends: ["gpu", "cpu"],
    contextWindow: 32768, // placeholder — verify against the HF model card, see comment above
  },

  // ---------------------------------------------------------------------
  // runtime: "llama-cpp" (GGUF). Every field below other than `id`/`name`
  // is taken VERBATIM from
  // docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §8/§10,
  // which verified each one first-hand against huggingface.co (GGUF headers
  // read by HTTP Range request, `gated` flags, `lfs.oid` cross-checked
  // against `x-linked-etag`). The network-derived four plus `revision` live
  // in catalog-data.json and are written by `npm run pin-local-models`.
  //
  // `id` and `name` are the two fields NOT taken verbatim, and only for the
  // Gemma pair: the decision doc wrote them as `gemma-4-e2b-it` /
  // `gemma-4-e4b-it` because §1/§5 assumed these entries REPLACED the
  // like-named litert-lm ones. They don't — both runtimes ship side by side
  // — and `id` is a primary key here in three independent ways (the
  // `catalog-data.json` object key, the `models/<id>/<soc>/` download slot,
  // and the provider's registered pi-ai model id), so a duplicate would be a
  // silent collision rather than a type error. Hence the `-gguf` suffix and
  // the disambiguated display names. The Qwen pair needs neither: `qwen3.5-*`
  // does not collide with the litert-lm `qwen3-*`.
  //
  // The Gemma pair's `hfRepo`/`quant` (and catalog-data.json's `revision`)
  // are ALSO no longer §10 tier 1 verbatim: 2026-08-01, user-directed, they
  // were swapped to the QAT repos recorded as §10's tier-2 rows (a "one-line,
  // pre-verified change" per §5's original text). See the dated amendment at
  // the end of §5 and the per-entry comments below for the rationale.
  //
  // `backends: ["cpu"]` is not a hedge: `llama-cpp-sys-2`'s default features
  // build ggml's CPU backend only (see `ACTIVE_BACKEND` in
  // `llama_cpp_engine.rs`), so "gpu"/"npu" here would be a lie the Settings
  // row would then print. `LocalModelSection.tsx`'s `formatBackendsLabel`
  // overrides the field entirely for a llama-cpp row anyway.
  {
    id: "qwen3.5-0.8b",
    name: "Qwen3.5 0.8B",
    // Swapped from unsloth/Qwen3.5-0.8B-GGUF to the MTP-BUNDLED build of the
    // same weights at the same quant (2026-08-03, user-directed — see the
    // decision doc §5's second dated amendment). Qwen3.5's MTP head ships
    // INSIDE the single GGUF (the converter's default; the separate
    // `mtp-*.gguf` form is the opt-in alternative and is not what this is),
    // so this is a one-string repo change, not a multi-artifact schema.
    //
    // The head is NOT used yet — speculative decoding is unimplemented on the
    // llama-cpp engine. It is shipped early so a device that downloads the
    // model today already holds the artifact MTP will need, and pays no
    // second download when it lands. Cost: +17,181,856 B (+3.23%) here.
    hfRepo: "unsloth/Qwen3.5-0.8B-MTP-GGUF",
    runtime: "llama-cpp",
    requiresHfToken: false,
    // <tool_call>-delimited JSON, embedded in the GGUF's own chat template,
    // with an upstream llama.cpp PEG fixture (decision doc §3).
    //
    // RE-VERIFIED 2026-08-03 against the MTP artifact itself, because the swap
    // carries a NEWER publisher chat template along with the head (7,991 vs
    // 7,816 chars, three `raise_exception` guards dropped — revision skew, not
    // an MTP effect). `cargo test -p tauri-plugin-local-llm` with
    // PIDROID_GGUF_TEST_MODEL_TOOLS pointed at this exact file still emits a
    // structured tool call under a lazy grammar that actually arms, and still
    // streams `<think>` reasoning as ThinkingDelta. Both flags hold.
    toolCalling: true,
    // enable_thinking, <think>/</think> — `response-text-scanner.ts` already
    // knows this delimiter family, so no scanner change is needed here.
    thinking: true,
    backends: ["cpu"],
    contextWindow: 32768, // native 262144 — see the comment above this array
    quant: "Q4_K_M",
  },
  {
    id: "qwen3.5-9b",
    name: "Qwen3.5 9B",
    // Same MTP-bundled swap as the 0.8B entry above — see its comment.
    // Cost here: +188,304,512 B (+3.31%).
    //
    // The 0.8B is the entry the re-verification actually ran on (5.9 GiB does
    // not fit in the verification sandbox). Same publisher, same conversion
    // pipeline, same `nextn_predict_layers = 1`, same +15 tensors, and the two
    // repos' templates differ only in the 9B's one-character length — so the
    // flags below carry by inference, not by measurement. Stated plainly here
    // rather than left implicit.
    hfRepo: "unsloth/Qwen3.5-9B-MTP-GGUF",
    runtime: "llama-cpp",
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["cpu"],
    contextWindow: 32768, // native 262144
    quant: "Q4_K_M",
  },
  {
    id: "gemma-4-e2b-it-gguf",
    name: "Gemma 4 E2B (instruction-tuned, QAT, GGUF)",
    // Swapped from the plain unsloth/gemma-4-E2B-it-GGUF (Q4_K_M) to the QAT
    // repo (2026-08-01, user-directed — see decision doc §5's dated
    // amendment): unsloth's Dynamic 2.0 mix over Google's QAT weights, ~1.2
    // GiB smaller combined across both Gemma entries. Not a quality
    // judgement over Q4_K_M — nothing has been measured on a tool-calling
    // workload for either option, which is still the open question.
    hfRepo: "unsloth/gemma-4-E2B-it-qat-GGUF",
    runtime: "llama-cpp",
    requiresHfToken: false,
    // Better than "inferred": llama.cpp carries a SPECIALIZED Gemma 4
    // tool-call parser (COMMON_CHAT_FORMAT_PEG_GEMMA4) at the pinned
    // `llama-cpp-sys-2` vendoring (decision doc §4).
    toolCalling: true,
    // Gemma 4 delimits thinking with `<|channel>thought`/`<channel|>` and
    // contains ZERO `<think>` tags (decision doc §4, read from the real
    // template). On the LITERT-LM entries above that is a problem, because
    // their thinking reaches the UI through `response-text-scanner.ts`, which
    // only knows the `<think>`/`<thinking>` families.
    //
    // It is NOT a problem here, and the difference is the runtime, not the
    // model: on the llama-cpp path the reasoning never reaches that scanner.
    // llama.cpp's own Gemma 4 parser (`common_chat_params_init_gemma4`) sets
    // `thinking_start_tag = "<|channel>thought"` / `thinking_end_tag =
    // "<channel|>"` and routes the block into `reasoning_content`, which
    // `generate.rs` emits as `LlmEvent::ThinkingDelta` and `event-adapter.ts`
    // handles directly — bypassing the scanner. Proven by
    // `llama::chat_shim::tests::gemma4s_channel_thinking_is_extracted_as_reasoning_not_answer_text`,
    // which parses a real `<|channel>thought … <channel|>` turn through the
    // Gemma 4 parser and asserts the split.
    //
    // RESIDUAL (host-verified, not device-verified): that test drives a
    // synthetic template carrying the literal chat.cpp keys Gemma 4 off
    // (`'<|tool_call>call:'`), so it proves the PARSER handles the
    // delimiters. It does not prove the shipped GGUF's own embedded template
    // is classified as Gemma 4 on a device — that needs a real load, which
    // has not happened. See docs/architecture/local-llm.md's "What remains
    // unverified".
    thinking: true,
    backends: ["cpu"],
    contextWindow: 32768, // native 131072
    quant: "UD-Q4_K_XL",
  },
  {
    id: "gemma-4-e4b-it-gguf",
    name: "Gemma 4 E4B (instruction-tuned, QAT, GGUF)",
    // Same swap as the E2B entry above — see its comment for the rationale
    // and the decision doc §5 amendment this implements.
    hfRepo: "unsloth/gemma-4-E4B-it-qat-GGUF",
    runtime: "llama-cpp",
    requiresHfToken: false,
    toolCalling: true,
    // Same family as the E2B entry above — see its comment for why the
    // `<|channel>` delimiters are handled on this runtime (llama.cpp's own
    // Gemma 4 parser, not `response-text-scanner.ts`) and what is left
    // unverified.
    thinking: true,
    backends: ["cpu"],
    contextWindow: 32768, // native 131072
    quant: "UD-Q4_K_XL",
  },
];

function buildCatalog(data: CatalogData, authoredModels: readonly AuthoredModelEntry[] = AUTHORED_MODELS): LocalModelEntry[] {
  return authoredModels.map((authored) => {
    // Fall back to the unpinned shape if catalog-data.json is missing an id
    // entirely (e.g. a new AUTHORED_MODELS entry added before the next pin
    // run) rather than throwing at import time — every consumer already has
    // to handle the unpinned case.
    const networkData = data[authored.id] ?? UNPINNED_DATA;
    return {
      ...authored,
      ...networkData,
    };
  });
}

/**
 * E2E test-only catalog override (Task 10, Playwright coverage for Settings
 * "Local model" flows — see tests/e2e/local-model-settings.spec.ts). Gated
 * behind `import.meta.env.PIDROID_E2E === "1"`, set only by
 * playwright.config.ts's webServer command (see vite.config.ts's PIDROID_E2E
 * comment for why this is deliberately a separate flag from
 * PIDROID_TEST_SEAM). Mirrors the test-seam pattern used elsewhere (e.g.
 * src/agent/worker.ts's `PIDROID_TEST_SEAM` blocks): the branch is dead code
 * in every build except the E2E dev server, since vite.config.ts's `define`
 * bakes `import.meta.env.PIDROID_E2E` to the literal string `""` everywhere
 * else and esbuild/rollup eliminate the unreachable branch.
 *
 * The real committed catalog-data.json is intentionally all-unpinned (see
 * the module doc comment above — huggingface.co was proxy-blocked at
 * authoring time), so it cannot exercise the download/verify/ready,
 * gated-download-needs-token, or not-downloadable UI states on its own. This
 * override substitutes a small synthetic catalog with all three shapes at
 * once: `qwen3-0.6b` (pinned, no token required — happy/failure/corrupt/
 * cancel/restart-reattach paths), `qwen3-8b` (pinned, `requiresHfToken: true`
 * — the token-row/gated-download path), and `gemma-4-e2b-it` (left
 * unpinned — the "not yet available" row). Ids are kept identical to the
 * real catalog's so `modelRelativePath`/`isPinned`/localStorage key helpers
 * (all keyed by `entry.id`) exercise the exact same code paths a production
 * catalog entry would.
 *
 * `llama-guard-7b-gguf` (Task 9 of
 * docs/superpowers/plans/2026-07-31-local-llm-llama-cpp.md, added alongside
 * the Settings runtime badge/backend-label work): pinned, `runtime:
 * "llama-cpp"`. The real catalog ships every entry as `runtime: "litert-lm"`
 * (this feature ships dormant — see `LocalLlmRuntime`'s doc comment), so
 * this is the ONLY fixture that exercises the llama-cpp UI paths — the
 * runtime badge/backend label rendering a llama-cpp row correctly, and the
 * cross-tab journey (`tests/e2e/local-model-runtime-journey.spec.ts`)
 * proving Settings' choice of a llama-cpp model actually reaches the
 * worker's `plugin:local-llm|load_model` call with `runtime: "llama-cpp"`
 * and a `model.gguf` path. No id collision risk with the real catalog (it
 * has no llama-cpp entries to collide with), unlike the three litert-lm
 * fixtures above.
 *
 * `llama-guard-7b-gguf` additionally carries a `google-tensor-g5` variant
 * in `E2E_TEST_CATALOG_DATA` (fix round 1, Task 9 review, Important 1) whose
 * OWN `runtime` is `"litert-lm"` — deliberately the OPPOSITE of the parent
 * entry's `"llama-cpp"`. This is the only fixture anywhere in the suite
 * (real catalog or E2E override) where a variant's runtime differs from its
 * parent's; without it, nothing distinguished a correct per-slot
 * `runtimeForSlot(entry, soc)` resolution from the simpler-but-wrong
 * `entry.runtime` in the Settings UI — a reviewer's mutation test proved
 * exactly that by swapping the two and watching every local-model E2E test
 * stay green.
 */
const E2E_TEST_AUTHORED_MODELS: readonly AuthoredModelEntry[] = [
  {
    id: "qwen3-0.6b",
    name: "Qwen3 0.6B (E2E test)",
    hfRepo: "litert-community/Qwen3-0.6B",
    runtime: "litert-lm",
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["gpu", "cpu"],
    contextWindow: 32768,
  },
  {
    id: "qwen3-8b",
    name: "Qwen3 8B (E2E test, gated)",
    hfRepo: "litert-community/Qwen3-8B",
    runtime: "litert-lm",
    requiresHfToken: true,
    toolCalling: true,
    thinking: true,
    backends: ["gpu", "cpu"],
    contextWindow: 32768,
  },
  {
    id: "gemma-4-e2b-it",
    name: "Gemma 4 E2B (E2E test, unpinned)",
    hfRepo: "litert-community/gemma-4-E2B-it-litert-lm",
    runtime: "litert-lm",
    requiresHfToken: false,
    toolCalling: true,
    // Gemma 4 is a thinking model and reasons by DEFAULT (Google's "Thinking
    // mode in Gemma" docs; `enable_thinking` is the documented off switch,
    // passed as a chat-template kwarg the same way Qwen3's is).
    //
    // CAVEAT, unverified on device: Gemma 4 is documented as delimiting its
    // thinking with `<|channel>thought . <channel|>` rather than `<think>`.
    // `response-text-scanner.ts` only knows the `<think>`/`<thinking>`
    // families, so if this conversion's template emits the channel form the
    // thinking will render as ordinary answer text - the exact bug the
    // scanner fixes for Qwen3. Confirm the delimiters against a real
    // generation and add the pair to THINKING_OPEN/CLOSE_MARKERS if they
    // differ.
    thinking: true,
    backends: ["gpu", "cpu"],
    contextWindow: 32768,
  },
  {
    id: "llama-guard-7b-gguf",
    name: "Llama Guard 7B (E2E test, llama.cpp)",
    hfRepo: "TheBloke/LlamaGuard-7B-GGUF",
    runtime: "llama-cpp",
    requiresHfToken: false,
    toolCalling: true,
    thinking: false,
    // CPU-only on Android today (Task 5/6 of the llama.cpp plan) — this
    // fixture's `backends` intentionally does NOT include "gpu"/"npu" even
    // though the field's own doc comment scopes it to litert-lm's fallback
    // order; a llama-cpp entry that listed "gpu" here would already be
    // lying before the Settings UI even renders it. See
    // `formatBackendsLabel` in LocalModelSection.tsx, which overrides this
    // field entirely for a llama-cpp row rather than trusting it.
    backends: ["cpu"],
    contextWindow: 4096,
    quant: "Q4_K_M",
  },
];

const E2E_TEST_CATALOG_DATA: CatalogData = {
  "qwen3-0.6b": {
    pinned: true,
    url: "https://e2e-test.invalid/qwen3-0.6b.litertlm",
    fileName: "qwen3-0.6b.litertlm",
    sizeBytes: 600_000_000,
    sha256: "111111111111111111111111111111111111111111111111111111111111111a", // 64 hex chars
  },
  "qwen3-8b": {
    pinned: true,
    url: "https://e2e-test.invalid/qwen3-8b.litertlm",
    fileName: "qwen3-8b.litertlm",
    sizeBytes: 8_000_000_000,
    sha256: "222222222222222222222222222222222222222222222222222222222222222b", // 64 hex chars
  },
  "gemma-4-e2b-it": UNPINNED_DATA,
  "llama-guard-7b-gguf": {
    pinned: true,
    url: "https://e2e-test.invalid/llama-guard-7b-gguf.gguf",
    fileName: "llama-guard-7b-gguf.gguf",
    sizeBytes: 700_000_000,
    sha256: "333333333333333333333333333333333333333333333333333333333333333c", // 64 hex chars
    // Fix round 1 (Task 9 review, Important 1): a variant whose OWN runtime
    // deliberately differs from its parent entry's ("litert-lm" here vs the
    // parent's "llama-cpp") — the exact shape Task 8's `runtimeForSlot`
    // exists to resolve correctly. Without a fixture like this anywhere in
    // the suite, a reviewer's mutation test proved `runtimeForSlot(entry,
    // slot.soc)` could be replaced with the wrong-but-simpler `entry.runtime`
    // at both its Settings-UI call sites and every local-model E2E test
    // would still stay green. See
    // tests/e2e/local-model-settings.spec.ts's "a variant's own runtime
    // overrides its parent's on the badge/backend label" test, which this
    // fixture exists to drive.
    variants: [
      {
        vendor: "google",
        soc: "google-tensor-g5",
        runtime: "litert-lm",
        backends: ["npu", "gpu", "cpu"],
        url: "https://e2e-test.invalid/llama-guard-7b-gguf-tensor.litertlm",
        fileName: "llama-guard-7b-gguf-tensor.litertlm",
        sizeBytes: 750_000_000,
        sha256: "444444444444444444444444444444444444444444444444444444444444444d", // 64 hex chars
        pinned: true,
      },
    ],
  },
};

export const LOCAL_MODEL_CATALOG: LocalModelEntry[] =
  import.meta.env.PIDROID_E2E === "1"
    ? buildCatalog(E2E_TEST_CATALOG_DATA, E2E_TEST_AUTHORED_MODELS)
    : buildCatalog(catalogData as CatalogData);

/** Narrows a `LocalModelEntry` to one whose network-derived fields are all
 * verified non-null. Prefer this over checking `entry.pinned` alone. */
export function isPinned(
  entry: LocalModelEntry,
): entry is LocalModelEntry & { pinned: true; url: string; fileName: string; sizeBytes: number; sha256: string } {
  return (
    entry.pinned &&
    entry.url !== null &&
    entry.fileName !== null &&
    entry.sizeBytes !== null &&
    entry.sha256 !== null
  );
}

/** Narrows a `LocalModelVariant` to one whose network-derived fields are all
 * verified non-null. Prefer this over checking `variant.pinned` alone. */
export function isVariantPinned(
  v: LocalModelVariant,
): v is LocalModelVariant & { url: string; fileName: string; sizeBytes: number; sha256: string } {
  return v.pinned && v.url !== null && v.fileName !== null && v.sizeBytes !== null && v.sha256 !== null;
}

/** Sanitizes a `ResolvedArtifact.soc` value (`"portable"` or a catalog-authored
 * `"<vendor>-<sku>"` string, see `LocalModelVariant.soc`) into a filesystem-safe
 * path segment. Catalog `soc` values are already `[a-z0-9-]` only
 * (`scripts/pin-local-models.mjs`'s `parseVariant`), so this is defensive
 * belt-and-suspenders, not the real containment guarantee — the native
 * file-downloader plugin independently canonicalizes and rejects any path
 * that resolves outside the downloads root regardless of what this returns. */
function sanitizeSocSegment(soc: string): string {
  const cleaned = soc.toLowerCase().replace(/[^a-z0-9-]/g, "-");
  if (!cleaned) throw new Error(`modelRelativePath: soc "${soc}" sanitized to an empty path segment`);
  return cleaned;
}

/**
 * Which runtime backs a specific on-disk slot: the "portable" slot always
 * means the parent entry's own runtime, and a per-SoC slot means that
 * VARIANT's own `runtime` — not the parent's. A variant is free to declare a
 * different runtime than its parent entry (e.g. an NPU-optimized
 * `.litertlm` variant alongside a portable GGUF fallback), so the filename
 * one variant's slot resolves to must come from that variant, never from
 * sibling data. Falls back to the parent entry's runtime when `soc` doesn't
 * match any of `entry.variants` (covers `"portable"` itself, and any soc
 * with no variant record at all — never throws, since every caller of
 * `modelRelativePath` needs a path even before a variant is known/pinned).
 *
 * Shared by `modelRelativePath` below and `orphan-sweep.ts`'s runtime-
 * mismatch check, the two places that need a slot's ACTUAL artifact
 * filename rather than the parent entry's.
 */
export function runtimeForSlot(entry: LocalModelEntry, soc: string): LocalLlmRuntime {
  if (soc === "portable") return entry.runtime;
  return entry.variants?.find((v) => v.soc === soc)?.runtime ?? entry.runtime;
}

/**
 * Which acceleration backends actually apply to a specific slot — same
 * "portable means the parent, a per-SoC slot means that VARIANT's own
 * field" shape as `runtimeForSlot`, added alongside it (fix round 1, Task 9
 * review, Important 1): a variant free to declare its own `runtime` is
 * equally free to declare its own `backends` (e.g. an NPU-capable
 * `litert-lm` variant alongside a CPU-only `llama-cpp` portable build), and
 * a caller that renders a per-slot backend label must not fall back to the
 * PARENT's `backends` for a slot that has its own. Falls back to the
 * parent's `backends` for the same reasons `runtimeForSlot` falls back to
 * `entry.runtime` — covers `"portable"` itself and any soc with no variant
 * record.
 */
export function backendsForSlot(entry: LocalModelEntry, soc: string): LocalLlmBackend[] {
  if (soc === "portable") return entry.backends;
  return entry.variants?.find((v) => v.soc === soc)?.backends ?? entry.backends;
}

/**
 * Whether ANY slot in `catalog` — an entry's own "portable" slot or any of its
 * variants' — runs on llama.cpp.
 *
 * Exists for one caller: the Settings "Constrained decoding" control, whose
 * "Always on" option arms llama.cpp's grammar sampler and with it the
 * `GGML_ASSERT(!stacks.empty())` / `abort()` path that terminates the app
 * PROCESS rather than failing the turn (see `constrained_decoding_enabled_for`
 * in the plugin's `llama/generate.rs`, and docs/architecture/local-llm.md's
 * "llama.cpp's own constrained decoding"). That setting is global, not
 * per-entry, so the question the UI actually needs answered is "can this
 * setting reach a llama.cpp decode at all" — a property of the whole catalog,
 * not of whichever model happens to be selected right now.
 *
 * Derived from the catalog rather than hardcoded so the warning self-retires
 * if the llama-cpp entries are ever removed, and so a llama-cpp VARIANT hung
 * off a litert-lm parent (a shape `runtimeForSlot` explicitly supports) still
 * counts.
 */
export function hasLlamaCppSlot(catalog: readonly LocalModelEntry[]): boolean {
  return catalog.some(
    (entry) => entry.runtime === "llama-cpp" || (entry.variants ?? []).some((v) => v.runtime === "llama-cpp"),
  );
}

/** Composes the on-disk path (relative to the downloader plugin's downloads
 * root) a specific VARIANT of a catalog entry's file lives/will live at:
 * `models/<id>/<soc>/model.litertlm` or `models/<id>/<soc>/model.gguf`,
 * depending on that VARIANT's own runtime (see `runtimeForSlot`). `soc` is a
 * `ResolvedArtifact.soc` value (`"portable"` or a vendor/SoC-specific
 * string, see `./select-variant`) — each variant gets its own slot so a
 * device can keep the portable AND a hardware-optimized build downloaded at
 * the same time (see
 * docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md).
 * Before that design this returned one fixed variant-independent path; every
 * caller now resolves the artifact it means via `selectArtifact` first and
 * passes its `soc` here. */
export function modelRelativePath(entry: LocalModelEntry, soc: string): string {
  return `models/${entry.id}/${sanitizeSocSegment(soc)}/${artifactFileName(runtimeForSlot(entry, soc))}`;
}

/**
 * Filename suffix marking a slot's STAGING artifact — the destination an
 * "update available" re-download writes to while the artifact already on disk
 * stays in place and stays loadable.
 *
 * Why staging exists at all: `tauri-plugin-file-downloader` already downloads
 * every file to an internal temp path and atomically moves it onto the
 * caller's requested destination once DownloadManager reports the transfer
 * complete (see `DownloaderPlugin.kt`'s TEMP_SUFFIX). That protects the old
 * file for the duration of the TRANSFER, but the move happens BEFORE anything
 * hashes the result — so a download that completes with the wrong bytes (a
 * proxy error page served with HTTP 200, a truncated CDN response) replaces a
 * perfectly good model before `verifyDownloadedFile` ever runs, and that
 * function's mismatch branch then deletes it, leaving the device with nothing.
 * Aiming the update at a staging filename inside the SAME slot directory adds
 * the missing step: hash first, and only promote (an atomic same-directory
 * rename, `plugin:file-downloader|promote_staged_file`) once the bytes are
 * known to match the catalog's pinned sha256.
 *
 * MIRRORED IN RUST as `STAGED_UPDATE_SUFFIX` in
 * `src-tauri/plugins/tauri-plugin-file-downloader/src/paths.rs`, which is what
 * derives the promotion destination by stripping it. The two must agree; they
 * cannot share a definition across the language boundary, so each carries a
 * pointer to the other. A mismatch fails loudly and harmlessly (`promote_staged_file`
 * rejects any path that does not end in its own suffix, so nothing is moved).
 *
 * Deliberately distinctive rather than a common `.new`/`.tmp`: `orphan-sweep.ts`
 * recognizes it by exact suffix to keep the startup sweep from reaping a
 * staging file mid-download, and a suffix a real artifact could plausibly end
 * in would make that recognition ambiguous.
 */
export const STAGED_UPDATE_SUFFIX = ".pidroid-update-staged";

/** The staging destination for a slot's update download — `modelRelativePath`
 * plus `STAGED_UPDATE_SUFFIX`, i.e. a sibling of the artifact it will replace,
 * inside the same `models/<id>/<soc>/` directory. Same directory on purpose:
 * promotion is a `rename(2)`, which is only atomic within one filesystem. */
export function stagedUpdateRelativePath(entry: LocalModelEntry, soc: string): string {
  return `${modelRelativePath(entry, soc)}${STAGED_UPDATE_SUFFIX}`;
}
