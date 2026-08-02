# MTP / Speculative Decoding for the llama.cpp Runtime — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Draft-and-verify decoding on the llama.cpp on-device runtime, using Gemma 4's companion MTP drafter GGUF, behind the `speculative_decoding` control that already exists end to end.

**Architecture:** A catalog entry gains a second, optional artifact — a *drafter* — downloaded into the same per-SoC slot as the weights. `LlamaCppEngine::load` loads both GGUFs, builds a target context and an MTP draft context bound to it via llama.cpp's `ctx_other`, and hands both to `llama-cpp-2`'s `MtpSpeculative` wrapper. The decode loop asks the drafter for up to N tokens, decodes them as one batch against the target, accepts the longest matching prefix, and rolls the rest back. **No new C++ shim:** unlike `common_chat_*`, the `common_speculative_*` surface is already exposed by the pinned crates (see Finding 5 below). The wire protocol gains a drafter path and a draft depth; the `"auto"|"on"|"off"` selector, the Settings control and the `supports_speculative_decoding` capability field are **reused, not re-invented**.

**Tech Stack:** Rust (`llama-cpp-2` `=0.1.153`'s `speculative` module + `LlamaModel::new_context_with_ctx_other` + `LlamaContextType::Mtp`; `llama-cpp-sys-2` `=0.1.153`'s `llama_rs_mtp_speculative_*`), Tauri 2 plugin, TypeScript/React, vitest, Playwright, `npm run test:desktop`, Android NDK + CMake.

**Predecessor plan (read its "Execution status" and "Global Constraints" first):** [`2026-07-31-local-llm-llama-cpp.md`](2026-07-31-local-llm-llama-cpp.md)
**Locked model catalog (read §4 and §10 before Task 3):** [`../decisions/2026-08-01-llama-cpp-model-catalog.md`](../decisions/2026-08-01-llama-cpp-model-catalog.md)
**Version choice (read §10 before Task 6):** [`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md)
**Existing MTP force control:** [`2026-07-31-mtp-force-setting.md`](2026-07-31-mtp-force-setting.md)

---

## Status

**Not started.** This document is a plan, not a record. Nothing below has been implemented.

Everything in the "Findings" section *was* verified first-hand while writing this document, on
2026-08-02, in this environment. Everything in the "Tasks" section is a proposal.

---

## Findings this plan rests on — verified 2026-08-02

Each was re-derived from the artifact or the source, not taken on report. **Two of the five premises
this plan was commissioned on turned out to be wrong**, and both corrections make the work smaller.
Where a claim could not be checked here it is marked **UNVERIFIED** and stays that way.

### F1 — Qwen3.5 ships no MTP head, in any artifact we pin ✅ CONFIRMED

Parsed with the `gguf` Python package (`GGUFReader`):

| artifact | tensors | `nextn.*` tensors | `*.nextn_predict_layers` KV | KV count | arch |
|---|---|---|---|---|---|
| `Qwen3.5-0.8B-Q4_K_M.gguf` (local, `/root/.cache/pidroid-test-models/`) | 320 | none | absent | 49 | `qwen35` |
| `Qwen3.5-9B-Q4_K_M.gguf` (first 24 MiB range-fetched from the §10 pinned URL, zero-padded to the declared length so the reader could resolve tensor offsets) | 427 | none | absent | 49 | `qwen35` |

Repo listings via `https://huggingface.co/api/models/<repo>`, at the pinned revisions in the catalog
decision doc §10: `unsloth/Qwen3.5-0.8B-GGUF` and `unsloth/Qwen3.5-9B-GGUF` contain **no**
`mtp-*.gguf` — only quant variants of the weights plus `mmproj-{BF16,F16,F32}.gguf`. Upstream
`Qwen/Qwen3.5-0.8B` ships safetensors, tokenizer and configs only; no MTP artifact.

### F2 — llama.cpp 0.1.153 *does* load in-file MTP for `qwen35` ❌ PREMISE OVERTURNED

The commissioning brief said the `nextn.*` tensors are created "only under `case LLM_ARCH_STEP35` in
`llama-model.cpp` (~1383, ~1448)". That is not what the vendored source says.

- `llama-model.cpp:1382-1386` and `:1447-1451` are the **NVFP4 quantization-scale** blocks. They are
  not arch-gated and they only create `…_s` / `…_in_s` scale tensors *if `layer.nextn.eh_proj`
  already exists*. They are not the creation site.
- The real creation sites are the per-arch loaders under `llama.cpp/src/models/`. Eleven files
  create `nextn.*` tensors, and **`qwen35.cpp` and `qwen35moe.cpp` are two of them**:
  - `src/models/qwen35.cpp:16` reads `LLM_KV_NEXTN_PREDICT_LAYERS` into `hparams.n_layer_nextn`.
  - `src/models/qwen35.cpp:113-118` (`load_block_mtp`) creates `nextn.eh_proj`, `enorm`, `hnorm`,
    `embed_tokens`, `shared_head_head`, `shared_head_norm`.
  - `src/models/qwen35.cpp:485-489` is a full `LLM_GRAPH_TYPE_DECODER_MTP` draft head
    (`llama_model_qwen35::graph_mtp`), asserting `n_layer_nextn == 1`.
  - `src/models/qwen35moe.cpp:19`, `:136-141`, `:550-554` are the MoE analogue.
- `src/models/qwen35.cpp:40-41` even supports an **MTP-only** GGUF (`mtp_only` — set when
  `nextn_predict_layers > 0` but `blk.0.attn_norm.weight` is absent), i.e. a Qwen3.5 drafter shipped
  as a separate file would load too.

**The conclusion the brief drew still holds, but for a different reason.** We cannot do MTP on Qwen
today because of **F1 (the artifact)**, not because of the engine. If a publisher re-converts Qwen3.5
with the MTP block, or ships an `mtp_only` companion, the pinned llama.cpp would load it with no
vendoring change. Record that as an opportunity, not a dead end.

Vendored source root for every path above:
`/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/llama-cpp-sys-2-0.1.153/llama.cpp/`.

### F3 — the MTP speculative path needs a separate draft context ✅ CONFIRMED

- `common/speculative.cpp:1373` —
  `bool has_mtp = (enabled_configs & (1u << COMMON_SPECULATIVE_TYPE_DRAFT_MTP)) && params.draft.ctx_dft != nullptr;`
  A null `ctx_dft` silently drops MTP from the config list; it does not error.
- `common/common.h:364-370` — `need_n_rs_seq()` returns `draft.n_max` **only** when the type set
  contains `COMMON_SPECULATIVE_TYPE_DRAFT_MTP`, and `0` otherwise.
- `common/common.h:303` — `int32_t n_max = 3;` is the drafted-token default.
- `common/common.h:314` — `llama_context * ctx_dft = nullptr;`

Two adjacent facts worth carrying forward, both from the same file:

- `common/speculative.cpp:1382` — `static_assert(COMMON_SPECULATIVE_TYPE_COUNT == 9);` There are
  nine speculator types, and several are **n-gram based** (`NGRAM_SIMPLE`, `NGRAM_CACHE`,
  `NGRAM_MAP_K`, `NGRAM_MAP_K4V`, `NGRAM_MOD`) and need **no draft model and no second artifact at
  all**. They are out of scope for this plan (the catalog schema change is the point of it), but they
  are the cheap fallback if Task 1's gate fails — see "If Task 1 says no".
- The `n_max = 3` default is what `n_rs_seq` would have to cover *if* the target were recurrent.

### F4 — MTP is available to us via the two shipping Gemma 4 entries ✅ CONFIRMED, first-hand

`src/local-llm/catalog.ts:369` and `:414` ship `gemma-4-e2b-it-gguf` / `gemma-4-e4b-it-gguf` against
`unsloth/gemma-4-E{2,4}B-it-qat-GGUF` (the QAT swap recorded in the catalog decision doc §5's
2026-08-01 amendment). Both repos carry a drafter. Downloaded and parsed both drafters here:

| | `mtp-gemma-4-E2B-it.gguf` | `mtp-gemma-4-E4B-it.gguf` |
|---|---|---|
| size (bytes) | 59,235,648 | 59,678,016 |
| `general.architecture` | **`gemma4-assistant`** | **`gemma4-assistant`** |
| `general.name` | `E2B Assistant` | `E4B Assistant` |
| `general.size_label` | `77M` | `78M` |
| tensor count | 49 | 49 |
| `…​.nextn_predict_layers` | 4 | 4 |
| `…​.block_count` | 4 | 4 |
| `…​.embedding_length` | 256 | 256 |
| **`…​.embedding_length_out`** | **1536** | **2560** |
| `…​.attention.shared_kv_layers` | 4 | 4 |
| `…​.attention.sliding_window` | 512 | (not re-read) |

`embedding_length_out` is the decisive corroboration: it is the *target's* hidden size, and it
matches `gemma4.embedding_length` for the paired weights exactly (1536 for E2B, 2560 for E4B — see
the catalog decision doc §4's table). A drafter is bound to one specific weights file, not to a
family.

**The engine already knows this architecture.** In the vendored 0.1.153:
`src/llama-arch.cpp:60` registers `{ LLM_ARCH_GEMMA4_ASSISTANT, "gemma4-assistant" }`;
`src/llama-model.cpp:142-143` constructs `llama_model_gemma4_assistant`;
`src/models/gemma4-assistant.cpp:14-15` reads `nextn_predict_layers` and asserts it equals the layer
count; `src/llama-context.cpp:91-97` **throws** unless `params.ctx_other` is set for this arch; and
`src/llama-model.cpp:2151-2160` shares the drafter's KV layers with the target's via `ctx_other`.

**Byte-identity to the `MTP/` Q4_0 variant is CONFIRMED for E2B**, by LFS oid rather than by trusting
the decision doc: root `mtp-gemma-4-E2B-it.gguf` and `MTP/mtp-gemma-4-E2B-it-Q4_0.gguf` both report
size 59,235,648 and oid `586f2460b909008640981ec34060aa864e03c144fbabfb3173c4335087e4aae0`. The E4B
root alias's size matches the decision doc; its oid was **not** re-checked — **UNVERIFIED**.

**One trap found while parsing, not previously recorded anywhere:** the drafter declares
`general.file_type = 32`, which is `MOSTLY_BF16`, while it is in fact the Q4_0 build (same oid as the
`MTP/…-Q4_0.gguf`, and 59 MB against the real BF16 variant's 170,212,672 B). **Do not validate a
drafter by `general.file_type`.** Validate by `general.architecture == "gemma4-assistant"` and by
`embedding_length_out` matching the target's `embedding_length`.

### F5 — the Rust facade *does* expose the speculative API ❌ PREMISE OVERTURNED

The brief said `common_speculative_*` is C++-only like `common_chat_*`, and that we should write a
second shim following `shim/chat_shim.{h,cpp}`'s conventions. **There is nothing to write.** At the
pinned versions:

- `llama-cpp-sys-2-0.1.153/wrapper_common.cpp:153-340` implements a complete C surface over
  `common_speculative_*`: `llama_rs_mtp_speculative_{init,free,begin,process,draft,accept}`. Its
  `init` (`:189-217`) sets `params.types = { COMMON_SPECULATIVE_TYPE_DRAFT_MTP }`, `draft.ctx_tgt`,
  `draft.ctx_dft`, `n_max`, `n_min`, `p_min` and calls `common_speculative_init`. Declared in
  `wrapper_common.h:63-95`.
- `llama-cpp-sys-2-0.1.153/build.rs:571-594` compiles `wrapper_common.cpp` under
  `cfg!(feature = "common")` — a **default feature we already enable** (see the plugin's
  `Cargo.toml` comment block, which turns `common` on for the chat shim's sake).
- `llama-cpp-2-0.1.153/src/lib.rs:38` — `pub mod speculative;`. `src/speculative.rs` is a full RAII
  wrapper: `MtpSpeculative::{new,begin,process,draft,accept}` plus `MtpSpeculativeParams { n_max,
  n_min, p_min }` (defaults `3 / 0 / 0.0`) and `MtpSpeculativeError`.
- `llama-cpp-2-0.1.153/src/model.rs:818-842` — `LlamaModel::new_context_with_ctx_other`, whose doc
  comment names `LLM_ARCH_GEMMA4_ASSISTANT` explicitly as the reason it exists.
- `llama-cpp-2-0.1.153/src/context/params.rs:139-150` and `context/params/get_set.rs:151-158` —
  `LlamaContextType::Mtp` ⇄ `LLAMA_CONTEXT_TYPE_MTP`, settable on `LlamaContextParams`.

Three constraints that come with it, and that Task 1 exists to test:

1. `MtpSpeculative<'model>` **takes ownership** of both `LlamaContext<'model>` values. Our context
   lives inside a `self_cell` (`llama/context.rs`), so this is a real structural change to
   `llama_cpp_engine.rs`'s slot, not a drop-in call.
2. Both contexts carry the **same lifetime parameter**, but they will come from two *different*
   `LlamaModel`s. `LlamaContext<'a>`'s only lifetime-bearing field is `pub model: &'a LlamaModel`
   (`context.rs:26-34`), which reads as covariant, so the two should unify at the shorter lifetime —
   **reasoned from the type definition, not compiled. UNVERIFIED.**
3. The wrapper hardcodes sequence 0 (`LLAMA_RS_MTP_SEQ_ID`, `wrapper_common.cpp:162`) and
   `common_speculative_init(params, 1)`. Fine for our single-sequence engine; a blocker if we ever
   batch.

### F6 — `n_rs_seq` costs Gemma nothing ✅ CONFIRMED

`llama-arch.cpp:895-903` — `llm_arch_supports_rs_rollback` returns `true` for **`LLM_ARCH_QWEN35` and
`LLM_ARCH_QWEN35MOE` only**. `llama-context.cpp:55-58` clamps a requested `n_rs_seq` to 0 for every
other architecture, with a debug log.

Gemma 4 is attention + sliding-window, not hybrid-recurrent. **The Gemma MTP path needs no recurrent
snapshots and pays no snapshot RAM at any `n_rs_seq` value.** The 19.3 MiB (0.8B) / 50.3 MiB (9B)
per-snapshot cost measured on the predecessor branch is a **Qwen3.5-only** cost and it only returns
if an MTP-capable *recurrent* model ever ships. **Do not pre-emptively restore a non-zero
`N_RS_SEQ`** — `src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs:101` is `0` today and
its 80-line doc comment above it already prescribes the right fix ("derive it, do not restore a
constant"). Task 6 implements exactly that.

### F7 — the `speculative_decoding` surface is already plumbed ✅ CONFIRMED

Reuse this. Do not add a parallel control.

| layer | where |
|---|---|
| Pi RPC command | `src/pi-rpc/types.ts:141` — `{ type: "set_local_llm_speculative_decoding"; mode: "auto" \| "on" \| "off" }` |
| RPC client | `src/pi-rpc/client.ts:301-303` |
| RPC server | `src/agent/pi-rpc-server.ts:1371` |
| worker-side state | `src/extensions-default/local-model-provider.ts:188-204` (`SpeculativeDecodingMode`, get/set) |
| sent on load | `src/extensions-default/local-model-provider.ts:472`, `:517` |
| Settings control | `src/ui/LocalModelSection.tsx:516-524`, `:1317-1319` ("Speculative decoding (MTP)") |
| guest-js | `guest-js/index.ts:75-80` — `speculativeDecoding?: "auto" \| "on" \| "off"` |
| Rust request | `src/models.rs:15` — `pub speculative_decoding: Option<String>` |
| Rust capability | `src/models.rs:62`, `:167-170` — `supports_speculative_decoding: Option<bool>` on both `LoadModelResponse` and `StatusResponse` |
| unsupported-marker UX | `local-model-provider.ts:266`, `:275` |

`LlamaCppEngine::load` (`src/llama_cpp_engine.rs:275`) never reads `req.speculative_decoding`, and
returns `supports_speculative_decoding: None` at `:332` and `:451`. Only `LiteRtLmEngine` forwards
it (`src/litertlm_engine.rs:44`, `:76`).

### F8 — an MTP round trip is testable off-device ✅ CONFIRMED

`npm run test:desktop` (`package.json:27-29`) builds the real Tauri binary and drives it under
WebDriver against a **real `LlamaCppEngine` over real Tauri IPC** — the only suite that does so
without a device, because `desktop.rs` builds a real llama.cpp engine while `Runtime::LitertLm`
returns `UNSUPPORTED_PLATFORM` there. `tests/desktop/local-llm-llama.spec.ts` already covers load,
streaming, cancel, and the LiteRT-LM rejection. See `tests/desktop/README.md`.

**There is still no Android emulator in this environment (no KVM).** `npm run test:android` remains
BLOCKED here. `cargo check --target aarch64-linux-android` (~2 min) and `npm run test:android:build`
(~10 min) are not blocked and must still be run.

---

## Why this was excluded from llama.cpp v1 — and which reasons survive

The predecessor plan's Global Constraints say, verbatim: *"v1 scope, do not exceed: text-only (no
`mtmd`), single-file quants only (no multi-part GGUF), no speculative decoding."*
Four reasons were given at the time. **Three stand; one was mistaken.** Recorded so nobody
re-litigates in either direction.

1. **Not possible for Qwen at all.** ✅ **Still true, narrowed.** True because of the *artifact*
   (F1), not the engine (F2). The pinned llama.cpp would load a Qwen3.5 MTP block if one were
   published; none is.
2. **Possible for Gemma, blocked by the single-file constraint.** ✅ **Still true, and it is now the
   whole job.** The drafter exists, at 59 MB, in both shipping Gemma repos (F4). Nothing in the
   catalog, the pin script, the downloader or the Settings UI can express "this entry is two files".
3. **The facade does not expose the API.** ❌ **Wrong.** `llama-cpp-2 0.1.153` ships
   `MtpSpeculative`, and `llama-cpp-sys-2 0.1.153` ships the `llama_rs_mtp_speculative_*` C surface
   under the `common` feature we already enable (F5). **No shim is needed.** This was the largest
   single item in the imagined cost of this work and it does not exist.
4. **`n_rs_seq`'s RAM cost.** ✅ **Still true, but Qwen-only.** Gemma pays nothing (F6). The cost
   only returns for a hypothetical MTP-capable recurrent model.

**One more, historical:** the abandoned `=0.1.146` pin *also* foreclosed this — its
`llama_memory_recurrent::seq_rm` returns `false` for any partial truncation, so it can never roll a
recurrent state back at any setting. Lifting the pin to `0.1.153` removed **that one obstacle only**;
it did not, by itself, make MTP reachable. Reasons 1, 2 and 4 all survived the version bump.

---

## Global Constraints

- **Reuse the existing `speculative_decoding` surface (F7). Do not add a parallel one.** The
  `"auto" | "on" | "off"` selector, its Settings control, its Pi RPC command and the
  `supports_speculative_decoding` capability field all exist and are already wired from the UI to
  `LoadModelRequest`. This plan's job is to make the llama.cpp arm honour them, not to invent a
  second path. If you find yourself adding a new mode string, stop.
- **Do not write a `common_speculative_*` C++ shim.** F5. If a needed entry point genuinely is not
  reachable through `llama-cpp-2::speculative` + `llama_cpp_sys_2`, that is a Task 1 finding to
  escalate, not a green light to start a second shim — and if one is ever justified, it follows
  `shim/chat_shim.h`'s single `char **` out-param convention with `pidroid_chat_string_free`, it does
  not invent a second one.
- **`N_RS_SEQ` stays `0` for every non-Qwen3.5 load, and is *derived* when it is not.** F6. Never
  restore a constant. `context.rs:101`'s doc comment is the specification; follow it.
- **No performance claim may be made without a measurement.** No MTP speedup has been measured in
  this project, on any device, at any time. Do not write "faster" into a doc, a comment, a Settings
  string or a commit message without a number and the command that produced it. A correct MTP
  implementation can be *slower* than plain decoding when the acceptance rate is low.
- **A drafter is bound to one weights file.** F4 — pairing is `embedding_length_out` ==
  target's `embedding_length`. A drafter must never be downloaded, cached or reused across catalog
  entries, and a mismatched pair must fail loudly at load, not silently produce garbage.
- **Never validate a drafter by `general.file_type`** (F4's trap). Validate by
  `general.architecture` and the hidden-size pairing.
- **The single-file constraint is being lifted for a *second artifact*, not for multi-part GGUF.**
  `-00001-of-000N.gguf` shards stay rejected. `scripts/pin-local-models.mjs`'s existing multi-part
  rejection and its `NON_WEIGHT_GGUF_PREFIX_RE` blocklist (`:280`) must both survive **for the
  weights selection**; the drafter is selected by a *separate, deliberate* selector.
- **Existing catalog entries' weights must not move.** The on-disk weights path
  `models/<id>/<soc>/model.gguf` is a primary key three ways over. A schema change that renames it
  strands every already-downloaded model. The drafter gets a *new sibling filename in the same
  directory*.
- **Android build requires `source scripts/android-env.sh`** chained into the same shell command;
  Bash tool calls do not persist shell state.
- **Every Rust change must pass `cargo check --target aarch64-linux-android`**, not just a host
  check.
- **Never modify** `src/agent/local-llm/event-adapter.ts` or `src/agent/local-llm/request-mapping.ts`.
  MTP is invisible to the wire event union: drafted-then-accepted tokens are emitted as ordinary
  tokens. If you believe you need to touch either file, stop and escalate.

---

## File Structure

**Created:**
- `docs/superpowers/decisions/<date>-mtp-feasibility-spike.md` — Task 1's gate result
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/drafter.rs` — drafter GGUF load + pairing validation
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/speculate.rs` — `MtpSpeculative` ownership, draft-and-verify step
- `tests/local-llm-multi-artifact.test.ts` — catalog/path/orphan/pin-script unit tests
- `tests/e2e/local-model-speculative-journey.spec.ts` — Settings→download→Chat journey
- `tests/desktop/local-llm-mtp.spec.ts` — real-engine MTP round trip over real Tauri IPC

**Modified:**
- `src/local-llm/catalog.ts` — drafter artifact on `AuthoredModelEntry`/`LocalModelVariant`/`LocalModelEntry`; `modelArtifacts(entry, soc)`
- `src/local-llm/catalog-data.json` — second pinned artifact per llama-cpp entry
- `src/local-llm/orphan-sweep.ts` — accept the drafter filename as a known slot artifact
- `scripts/pin-local-models.mjs` — drafter selection alongside weights selection
- `src/ui/LocalModelSection.tsx` — multi-artifact download progress; speculative-decoding control truth for llama-cpp
- `src/extensions-default/local-model-provider.ts` — send the drafter path on load
- `src-tauri/plugins/tauri-plugin-local-llm/src/models.rs` — `drafter_path`, `draft_max_tokens`
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama_cpp_engine.rs` — drafter load, capability reporting
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs` — derived `n_rs_seq`, MTP context type
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/generate.rs` — draft-and-verify decode loop
- `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts` — guest types
- `scripts/check-llama-shim-symbols.sh` — extend the dangling-symbol guard to `llama_rs_mtp_speculative_*`
- `docs/architecture/local-llm.md` — MTP section

---

### Task 1: Feasibility spike — prove the loop on the host before touching product code

**First, and it is a gate.** This task produces **no product code**. Its deliverable is a decision
document and a throwaway host binary. Three of this plan's premises are structural claims about the
pinned crates that have never been compiled (F5's lifetime question, F4's "the drafter loads"
question, and whether the pair produces *correct* output). If any fails, Tasks 2-9 are wrong in
shape, not merely in detail.

**Files:**
- Create: `docs/superpowers/decisions/<date>-mtp-feasibility-spike.md`
- Create (throwaway, delete before commit or keep behind `#[cfg(test)]` + env gate): a host test or
  example under `src-tauri/plugins/tauri-plugin-local-llm/`

**Interfaces:**
- Consumes: `llama-cpp-2 = "=0.1.153"`'s `speculative`, `model::LlamaModel::new_context_with_ctx_other`, `context::params::LlamaContextType::Mtp`
- Produces: a GO / NO-GO ruling, and for GO the exact call sequence Tasks 6-7 implement

- [ ] **Step 1: Fetch the pair**

Weights and drafter, both from `unsloth/gemma-4-E2B-it-qat-GGUF` at revision
`66a399f68ddd113b06dff02fca9523e55465d11d` (catalog decision doc §10, tier-2 row 6):

- `gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf` — 2,620,370,976 B, sha256
  `e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889`
- `mtp-gemma-4-E2B-it.gguf` — 59,235,648 B, LFS oid
  `586f2460b909008640981ec34060aa864e03c144fbabfb3173c4335087e4aae0`

Put them in `~/.cache/pidroid-test-models/` alongside the existing GGUFs. **Check `df -h` first** —
llama.cpp's CMake build tree is large and this repo has filled a volume before.

- [ ] **Step 2: Load the drafter at all**

Load the weights with the existing `Model::load`, then the drafter the same way, and assert
`llama.cpp` accepts `gemma4-assistant`. Expect it to *succeed* at model load and to be usable only
once a paired context exists — `llama-context.cpp:91-97` throws
`"Gemma4Assistant requires ctx_other to be set (this is normal during memory fitting)"` for a
context built without it. **That throw is expected during llama.cpp's own memory-fitting pass**;
confirm whether it escapes to the caller or is swallowed internally, and record which.

- [ ] **Step 3: Build the paired contexts**

Target context as today. Drafter context via `LlamaModel::new_context_with_ctx_other(&backend,
params.with_ctx_type(LlamaContextType::Mtp), &target_ctx)`.

**This is where F5's constraint 2 is decided.** Both contexts must satisfy `MtpSpeculative<'model>`'s
single lifetime parameter while borrowing two different `LlamaModel`s. If the covariance reasoning is
wrong, this does not compile, and the fix is a structural one (own both models in one struct, or
transmute a raw pointer as `llama_cpp_engine.rs` already does for `LlamaModel.model`). **Record which
of the two it turned out to be** — that decision propagates straight into Task 6's `self_cell`
shape.

- [ ] **Step 4: Drive one draft-and-verify cycle**

`MtpSpeculative::new(target, draft, MtpSpeculativeParams { n_max: 3, n_min: 0, p_min: 0.0 })`
→ `begin(prompt_tokens)` → decode the prompt on the target → `process(&batch)` →
`draft(n_past, id_last, prompt_tokens)` → decode the drafted tokens against the target →
`accept(n_accepted)`.

Assert: it returns tokens, and the accepted-prefix rule is what you think it is. Read
`wrapper_common.cpp:268-340` before writing this — `draft` maps
`LLAMA_RS_STATUS_ALLOCATION_FAILED` to `MtpSpeculativeError::DraftOverflow` and the out-param
convention is `(ptr, cap, &mut out_len)`.

- [ ] **Step 5: Prove correctness, not just liveness**

The correctness risk of speculative decoding is that it changes the output. Greedy sampling makes
this checkable: **with temperature 0 / greedy sampling, the MTP-accelerated output must be
token-for-token identical to the same prompt decoded without MTP.** Run both, diff the token id
sequences, and record the result. A mismatch is a NO-GO or a bug, never "close enough".

Also record the acceptance rate you observed. **Do not convert it into a speedup claim** — a spike
on a desktop CPU says nothing about a phone.

- [ ] **Step 6: Check the cdylib link**

The `common_chat_*` dangling-symbol trap (`scripts/check-llama-shim-symbols.sh`) applies verbatim to
`llama_rs_mtp_speculative_*`: rustc applies no `-Wl,--no-undefined` to a cdylib, so an unreferenced
rlib is silently dropped and the failure surfaces as a `dlopen` error on device. Build a release
cdylib for `aarch64-linux-android` and `llvm-nm` it. Record whether the symbols are defined.
**UNVERIFIED today** — nothing in this repo has ever linked these symbols.

- [ ] **Step 7: Write the decision doc, and rule**

Record every command run, every version, and each of Steps 2-6 as PASS/FAIL. End with an explicit
**GO** or **NO-GO**.

**If Task 1 says NO-GO**, do not proceed to Task 2. Fall back to F3's n-gram speculators
(`COMMON_SPECULATIVE_TYPE_NGRAM_*`), which need no second artifact and therefore none of the catalog,
pin-script, downloader or UI work in Tasks 2-4 — a different and much smaller plan. Say so in the
doc rather than improvising.

- [ ] **Step 8: Verify and commit**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Expected: PASS both, with the existing 57+ tests still green and no product-code diff.

```bash
git add docs/superpowers/decisions/
git commit -m "docs(local-llm): MTP feasibility spike result"
```

---

### Task 2: Multi-artifact catalog entries

Pure TypeScript data layer. No Rust, no UI. This is the schema change the whole feature turns on.

**Files:**
- Modify: `src/local-llm/catalog.ts`
- Modify: `src/local-llm/orphan-sweep.ts`
- Test: `tests/local-llm-multi-artifact.test.ts` (create)

**Interfaces:**
- Consumes: Task 1's GO
- Produces:
  - `export interface LocalModelArtifact { kind: "weights" | "drafter"; url: string | null; fileName: string | null; sizeBytes: number | null; sha256: string | null; }`
  - `LocalModelEntry.drafter?: LocalModelArtifact | null` (and on `AuthoredModelEntry`, `LocalModelVariant`)
  - `export function drafterFileName(): string` → `"drafter.gguf"`
  - `export function modelArtifacts(entry: LocalModelEntry, soc: string): { kind, relativePath, url, sizeBytes, sha256 }[]`
  - `modelRelativePath(entry, soc)` — **signature and return value unchanged**, still the weights path

- [ ] **Step 1: Write the failing tests**

In `tests/local-llm-multi-artifact.test.ts`, cover at minimum:

- `modelRelativePath` returns `models/<id>/<soc>/model.gguf` for an entry **with** a drafter —
  i.e. adding a drafter does not move existing weights. This is the anti-regression test for the
  Global Constraint above; write it first.
- `modelArtifacts` returns one element for a drafterless entry and two, weights-first, for one with a
  drafter, with the drafter at `models/<id>/<soc>/drafter.gguf`.
- `modelArtifacts` resolves the drafter **per slot**, exactly as `runtimeForSlot`
  (`catalog.ts:669`) and `backendsForSlot` (`:687`) do — a variant's own drafter wins over the
  parent's, and a variant without one inherits. *This is the bug family the predecessor branch found
  five separate instances of; do not introduce a sixth.*
- A `runtime: "litert-lm"` entry with a drafter is a **type error** (drafter belongs only to
  llama-cpp), or if that cannot be expressed in the type system, a `buildCatalog` throw with a test
  pinning the message.
- Orphan sweep: `drafter.gguf` under a slot whose entry declares a drafter is **kept**; the same file
  under an entry that does **not** declare one is **orphaned** (covers a drafter left behind when an
  entry drops MTP).

- [ ] **Step 2: Run the tests to verify they fail**

Run: `npx vitest run tests/local-llm-multi-artifact.test.ts`
Expected: FAIL — `modelArtifacts` is not exported.

- [ ] **Step 3: Implement in `catalog.ts`**

Add `LocalModelArtifact` and `drafterFileName()` next to `artifactFileName` (`catalog.ts:50`). Add
the optional `drafter` field to the three interfaces, with a doc comment stating: it is llama-cpp
only; it is bound to *this entry's specific weights file* by `embedding_length_out` (F4); it is never
shared between entries.

Add `modelArtifacts(entry, soc)` next to `modelRelativePath` (`:729`), resolving the drafter through
the same slot-resolution shape as `runtimeForSlot`. **Leave `modelRelativePath` itself alone** —
every existing caller means "the weights", and there are only three
(`local-model-provider.ts:114`, `LocalModelSection.tsx:67`, `orphan-sweep.ts`).

Add the drafter to the two shipping Gemma entries (`catalog.ts:369`, `:414`) as
`drafter: { kind: "drafter", url: null, fileName: null, sizeBytes: null, sha256: null }` — unpinned;
Task 3 fills the network-derived values in `catalog-data.json`.

- [ ] **Step 4: Update the orphan sweep**

`parseModelSlotPath` (`orphan-sweep.ts:32-41`) hardcodes the two artifact filenames; add
`drafter.gguf`. The runtime-mismatch check at `:86` must gain the parallel drafter check: a
`drafter.gguf` under an entry with no declared drafter can never be selected again, so it is an
orphan. Keep the existing short-circuit ordering that guards the `.find()!`.

- [ ] **Step 5: Verify**

Run: `npx vitest run tests/local-llm-multi-artifact.test.ts && npm test && npm run build`
Expected: PASS all three. `npm run build` is load-bearing here — the new field is constructed in
several fixture files.

- [ ] **Step 6: Commit**

```bash
git add src/local-llm/ tests/local-llm-multi-artifact.test.ts
git commit -m "feat(local-llm): allow a catalog entry to declare a second artifact"
```

---

### Task 3: Pin two files per entry in the pin script

**Files:**
- Modify: `scripts/pin-local-models.mjs`
- Modify: `src/local-llm/catalog-data.json` (generated output)
- Test: extend `tests/local-llm-multi-artifact.test.ts` (or the script's existing test file)

**Interfaces:**
- Consumes: Task 2's `LocalModelArtifact`
- Produces: `export function selectDrafterSibling(siblings)`; `catalog-data.json` entries gain a `drafter` object with `url`/`fileName`/`sizeBytes`/`sha256`

- [ ] **Step 1: Write the failing tests, including the mutation guard**

The predecessor branch shipped a **vacuous** mutation test here once (its triage row 13) — deleting
the whole blocklist left 60 tests green because the fallback error string happened to contain the
asserted substring. Do not repeat that shape.

Required assertions:

- `selectGgufSibling(siblings, "UD-Q4_K_XL")` still returns the **weights** from a fixture whose
  sibling list is the real `unsloth/gemma-4-E2B-it-qat-GGUF` listing — root `mtp-gemma-4-E2B-it.gguf`
  and four `MTP/…` files included. `NON_WEIGHT_GGUF_PREFIX_RE` (`pin-local-models.mjs:280`) must stay
  live: deleting it must turn this test **red**, and the assertion must be on the selected filename,
  not on an error string.
- `selectDrafterSibling` on the same fixture returns exactly `mtp-gemma-4-E2B-it.gguf` — the
  **repo-root** alias, not any `MTP/…` variant. It is byte-identical to `MTP/…-Q4_0.gguf` (F4) and is
  the smallest of the set, but select it by *path*, not by size.
- `selectDrafterSibling` on the Qwen fixture (which has no `mtp-*.gguf`, F1) returns `null` — not a
  throw.
- Ambiguity is an error: two root-level `mtp-*.gguf` files must throw with a distinctive message,
  and the test must assert on **that** message and no other.

- [ ] **Step 2: Implement**

Add `selectDrafterSibling(siblings)` beside `selectGgufSibling` (`:322`). It is a **positive,
root-only match on the `mtp-` prefix** — the exact inverse of the weights selector's blocklist, and
deliberately so. Keep both. In `recordForRepo`, call it only for a `runtime: "llama-cpp"` row whose
catalog entry declares a drafter, and emit the four pinned fields under a `drafter` key.

Leave `CATALOG_REPOS` (`:71`) rows structurally alone — the drafter is derived from the same repo and
revision the weights are pinned against. A drafter from a *different* revision would be a pairing
hazard.

- [ ] **Step 3: Re-pin and inspect**

Run the pin script and diff `catalog-data.json`. Expect **exactly two** entries to gain a `drafter`
object (`gemma-4-e2b-it-gguf`, `gemma-4-e4b-it-gguf`) and **no** existing `url`/`sha256`/`sizeBytes`
value to change. Any weights-field churn is a bug in Step 2, not an acceptable rebase.

Cross-check the two drafter sizes against F4's table: 59,235,648 and 59,678,016.

- [ ] **Step 4: Verify**

Run: `npm test && npm run build`
Then run each mutation from Step 1 by hand and confirm the suite actually goes red.

- [ ] **Step 5: Commit**

```bash
git add scripts/pin-local-models.mjs src/local-llm/catalog-data.json tests/
git commit -m "feat(local-llm): pin the Gemma 4 MTP drafter alongside the weights"
```

---

### Task 4: Download and show two artifacts

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Modify: `src/extensions-default/local-model-provider.ts`
- Test: `tests/e2e/local-model-speculative-journey.spec.ts` (create) — **journey test, per AGENTS.md's layer-4 rule: this task spans Settings→Chat and must survive an unmount/remount. Write the spec before implementing.**

**Interfaces:**
- Consumes: Task 2's `modelArtifacts`, Task 3's pinned drafter fields
- Produces: a slot is "ready" only when **every** artifact it declares is downloaded and verified

- [ ] **Step 1: Write the journey spec first**

`tests/e2e/local-model-speculative-journey.spec.ts`, against the mocked Tauri IPC:

1. Settings → a Gemma llama-cpp entry shows a single combined download, sized as weights + drafter.
2. Mid-download unmount/remount restores progress for **both** artifacts (the persisted
   `entry.id -> downloadId` map at `LocalModelSection.tsx:387` is per-slot today and must become
   per-artifact, or the second download is orphaned on remount — this is the "persistence cycle gap"
   bug shape from `docs/dev/test-infrastructure.md`).
3. Weights complete + drafter still running ⇒ the slot is **not** "ready" and the model is not
   selectable.
4. Both complete ⇒ ready, and the Chat tab can select the model.
5. A drafterless entry (any Qwen llama-cpp row) is unchanged in every respect.

- [ ] **Step 2: Run it and watch it fail**

Run: `npx playwright test tests/e2e/local-model-speculative-journey.spec.ts`
Expected: FAIL.

- [ ] **Step 3: Implement**

Generalise the per-slot download state (`LocalModelSection.tsx:129-151`, `:640-770`, `:840-906`) from
one `downloadId`/`absolutePath` to a map keyed by artifact kind. Progress is the **sum** of bytes
across artifacts against the sum of `sizeBytes`; the slot reaches `ready` only when all artifacts
verify. Keep the placeholder-`downloadId` handling (`:148-151`) — it is subtle and correct.

Preserve the localStorage-key sweep's validity rule (`orphan-sweep.ts`'s `isKnownCatalogSlot`) —
extend the key, do not fork the rule.

- [ ] **Step 4: Verify**

Run: `npx playwright test tests/e2e/ && npm test && npm run build`
Expected: PASS. Also re-run the existing local-model journey specs — this touches shared state.

- [ ] **Step 5: Commit**

```bash
git add src/ui/LocalModelSection.tsx src/extensions-default/local-model-provider.ts tests/e2e/
git commit -m "feat(local-llm): download and verify a model's drafter alongside its weights"
```

---

### Task 5: Carry the drafter and the draft depth over the wire

Rust plumbing plus guest types. No engine behaviour yet — the fields arrive and are ignored, and the
suite stays green.

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/models.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts`
- Modify: `src/extensions-default/local-model-provider.ts`

**Interfaces:**
- Consumes: `speculative_decoding: Option<String>` (`models.rs:15`) — **already present, do not redeclare**
- Produces:
  - `LoadModelRequest.drafter_path: Option<String>`
  - `LoadModelRequest.draft_max_tokens: Option<u32>` (absent ⇒ llama.cpp's `n_max` default of 3, F3)
  - guest-js `loadModel({ drafterPath, draftMaxTokens, … })`

- [ ] **Step 1: Add the fields**

In `models.rs`, beside `speculative_decoding` (`:15`) and `context_size`. Doc-comment
`drafter_path`: it is the absolute path to this entry's **own** drafter; the engine validates the
pairing at load and fails loudly on a mismatch; it is meaningless for `runtime: "litert-lm"` (whose
MTP head is inside the `.litertlm` artifact) and must be `None` there.

- [ ] **Step 2: Send them from the provider**

`local-model-provider.ts:472` and `:517` already send `speculativeDecoding`. Add `drafterPath`,
resolved through Task 2's `modelArtifacts(entry, preferred.soc)` — **not** by string-appending to
`modelRelativePath`, so the slot-resolution rule stays in one place.

- [ ] **Step 3: Verify**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Then: `npm test && npm run build`
Expected: PASS all. Every `LoadModelRequest` construction site in the Rust tests
(`llama_cpp_engine.rs:506`, `:526`, `:592`, `:678`, `:706`, `:818`, `:903`, plus `engine.rs:314`)
needs the new fields; a missing one is a compile error, which is the point.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/ src/extensions-default/local-model-provider.ts
git commit -m "feat(local-llm): carry the drafter path and draft depth on load_model"
```

---

### Task 6: Load the drafter and build the paired contexts

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/drafter.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/mod.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama_cpp_engine.rs`

**Interfaces:**
- Consumes: Task 1's recorded call sequence and lifetime resolution; Task 5's wire fields
- Produces:
  - `Drafter::load(path) -> Result<Drafter>` with `validate_pairing(&target_model)`
  - `ContextParams { context_size, n_threads, n_rs_seq }` — `n_rs_seq` **derived**, defaulting to 0
  - `LlamaCppEngine::load` populating an `Option<Speculator>` in its slot
  - `supports_speculative_decoding: Some(bool)` on `LoadModelResponse`/`StatusResponse` for llama-cpp

- [ ] **Step 1: Write the failing tests**

Unconditional (no GGUF, no env var) where possible:

- `speculative_decoding: Some("off")` ⇒ no drafter is loaded even when `drafter_path` is present.
- `speculative_decoding: Some("on")` with `drafter_path: None` ⇒ an attributable error naming the
  missing drafter, **not** a silent downgrade. (`"auto"` with no drafter path ⇒ plain decoding, no
  error.)
- The derived `n_rs_seq` is `draft_max_tokens` when a drafter is active **and** the target arch is
  Qwen3.5/Qwen3.5-MoE, and `0` in every other case including every Gemma load (F6). Pin the whole
  table with one exact-comparison test — the predecessor branch used exactly this shape for
  `constrained_decoding_enabled_for` and it is the right one.
- **Release-before-load still holds with two models.** The predecessor's Critical OOM invariant
  (`load_releases_the_previous_model_before_attempting_the_new_one`, `llama_cpp_engine.rs:562`) must
  be extended: the drafter is released too, and deleting either release call must turn the suite red
  **without** `PIDROID_GGUF_TEST_MODEL` set. Mutation-verify both.
- Env-gated, behind the real GGUF pair: a drafter whose `embedding_length_out` does not match the
  target's `embedding_length` is rejected at load with a message naming both numbers.

- [ ] **Step 2: Implement `drafter.rs`**

Load the GGUF with the existing `Model::load` path (which already asserts GGUF magic). Then validate
the pairing per F4: `general.architecture` must be `gemma4-assistant` **for the Gemma pair** — do not
hardcode that as the only acceptable drafter arch, since F2 means a Qwen drafter is possible later —
and `embedding_length_out` must equal the target's `embedding_length`. **Do not read
`general.file_type`** (F4's trap).

If the metadata needed for this check is not reachable through `llama-cpp-2`'s model API, read it
with the same GGUF header parse `llama/model.rs` already does, and say so in a comment rather than
skipping the check.

- [ ] **Step 3: Derive `n_rs_seq`**

Replace the `N_RS_SEQ` constant's *use site* (`context.rs:155`), not the constant's documentation —
that 80-line comment is the specification and stays, updated to point here. `ContextParams` gains
`n_rs_seq: u32`; `LlamaCppEngine::load` computes it as `draft_max_tokens` when MTP is active and `0`
otherwise, and llama.cpp clamps it to 0 for every non-Qwen3.5 arch anyway (F6). Keep
`effective_n_rs_seq()` (`context.rs:207`) as the observability seam.

- [ ] **Step 4: Build the paired contexts and own them**

Target context unchanged. Drafter context via `new_context_with_ctx_other` with
`LlamaContextType::Mtp`. Wrap both in `MtpSpeculative`, following **Task 1's recorded resolution** of
the ownership/lifetime question — do not re-derive it here.

Report `supports_speculative_decoding: Some(true)` when a validated drafter is resident and
`Some(false)` otherwise, replacing the `None`s at `llama_cpp_engine.rs:332` and `:451`. That field is
already consumed by `local-model-provider.ts:330` and `:510`; this makes the llama-cpp arm honest.

- [ ] **Step 5: Verify**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Then re-run each Step 1 mutation by hand and confirm red.
Then: `bash scripts/check-llama-shim-symbols.sh` against a built artifact, extended per Task 9 if it
has not been yet.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/
git commit -m "feat(local-llm): load an MTP drafter and pair its context with the target"
```

---

### Task 7: Draft-and-verify in the decode loop

**This is where the correctness risk sits.** Everything before it is plumbing.

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/speculate.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/generate.rs`

**Interfaces:**
- Consumes: Task 6's resident `Speculator`
- Produces: `speculate::step(...) -> Result<StepOutcome>` — one draft-and-verify iteration, returning the accepted tokens; `generate.rs`'s loop calling it when a speculator is resident and falling through to the existing single-token path when not

- [ ] **Step 1: Write the failing tests**

- **Output identity under greedy sampling.** Env-gated against the real Gemma pair: the same prompt,
  decoded with and without MTP at temperature 0, must produce **identical token id sequences**. This
  is the single most important test in the plan. Task 1 Step 5 already proved it is achievable
  outside the engine; this pins it inside the engine.
- Cancellation mid-draft settles promptly and leaves no in-flight job (the predecessor's
  "generate must return promptly" contract, documented on `LocalLlmEngine::generate`).
- Stop sequences are honoured **within** an accepted draft batch, not only at batch boundaries — a
  drafted batch that straddles a stop sequence must truncate at it. `stream_decode.rs`'s incremental
  UTF-8 + stop-sequence decoder is the right place to check; read its `n_rs_seq` note at `:27`.
- A `MtpSpeculativeError` from any step degrades to plain decoding for the rest of the turn, with one
  `console.error`-grade log, rather than failing the turn.

- [ ] **Step 2: Implement the step**

`begin` once per turn; `process` after each target decode; `draft`; decode the drafted tokens as one
batch against the target; compare against what the target's own sampler would have chosen; accept the
matching prefix; `accept(n_accepted)`; roll the target's cache back past the rejected tail.

Two hazards inherited from the predecessor branch, both of which killed a process rather than a turn:

- **`llama_sampler_sample` already accepts internally.** Do not call `sampler.accept()` again. The
  double-accept emptied the grammar stacks and llama.cpp `abort()`ed.
- **`GGML_ASSERT(!stacks.empty())` (`llama-grammar.cpp:940`) `abort()`s past `catch_unwind`.**
  Constrained decoding is currently OFF by default for `Runtime::LlamaCpp`
  (`constrained_decoding_enabled_for` in `generate.rs`). **Leave it off.** Do not enable it as a side
  effect of this work; MTP + lazy grammars is a combination nobody has exercised.

- [ ] **Step 3: Keep the wire events unchanged**

Accepted tokens are emitted through the existing `LlmEvent` path, one at a time, in order. **No new
event variant.** `event-adapter.ts` and `request-mapping.ts` are not to be touched (Global
Constraints). If a batch of three accepted tokens cannot be expressed as three ordinary token
events, stop and escalate.

- [ ] **Step 4: Verify**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm` (with and without
`PIDROID_GGUF_TEST_MODEL` pointing at the Gemma pair), then
`source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`.
Expected: PASS. The greedy-identity test must genuinely run — check it is not SKIPping.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/
git commit -m "feat(local-llm): draft-and-verify decoding on the llama.cpp engine"
```

---

### Task 8: Make the Settings control tell the truth for llama-cpp

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Modify: `src/extensions-default/local-model-provider.ts`
- Test: extend `tests/e2e/local-model-speculative-journey.spec.ts`

**Interfaces:**
- Consumes: Task 6's `supports_speculative_decoding: Some(bool)` from the llama-cpp engine
- Produces: no new wire field; the existing control's copy, enablement and error path made correct for both runtimes

- [ ] **Step 1: Extend the journey spec**

- "Speculative decoding (MTP)" = **On** with a Gemma llama-cpp model selected ⇒ load succeeds and the
  status reports `supportsSpeculativeDecoding: true`.
- **On** with a Qwen llama-cpp model (no drafter, F1) ⇒ the existing unsupported-marker path
  (`local-model-provider.ts:266`, `:275`) fires with its existing copy, and the existing remedy text
  ("set … to Auto or Off in Settings → Local model") still matches what the UI offers.
- **Auto** on a drafterless entry ⇒ plain decoding, no error, no warning.
- Setting the mode in Settings and then switching to Chat applies it to the *next* load — cross-tab,
  which is why this is a journey test.

- [ ] **Step 2: Implement**

Minimal. The control, its persistence and its Pi RPC command all exist (F7). What changes is that
`supportsSpeculativeDecoding` is now sometimes `true` for a llama-cpp model, and the "unsupported"
copy must not claim the *runtime* cannot do MTP when it is really *this entry* that has no drafter.

- [ ] **Step 3: Verify**

Run: `npx playwright test tests/e2e/ && npm test && npm run build`

- [ ] **Step 4: Commit**

```bash
git add src/ui/ src/extensions-default/ tests/e2e/
git commit -m "feat(local-llm): report speculative-decoding support per entry, not per runtime"
```

---

### Task 9: Verification and documentation

**Files:**
- Create: `tests/desktop/local-llm-mtp.spec.ts`
- Modify: `tests/android/local-llm-llama.spec.ts`
- Modify: `scripts/check-llama-shim-symbols.sh`
- Modify: `docs/architecture/local-llm.md`
- Modify: this plan (execution status)

**Interfaces:**
- Consumes: everything above
- Produces: a real MTP round trip over real Tauri IPC, off-device; an honest record of what is still unverified

- [ ] **Step 1: Desktop end-to-end MTP round trip**

`tests/desktop/local-llm-mtp.spec.ts`, alongside the existing
`tests/desktop/local-llm-llama.spec.ts`'s four tests (load / stream / cancel / LiteRT-LM rejection).
This is the **only** layer that puts the real engine behind real Tauri IPC without a device (F8).

Cover: load the Gemma E2B QAT weights **plus** drafter through `plugin:local-llm`'s real
`load_model`; assert `supportsSpeculativeDecoding: true` comes back over the real IPC hop; stream a
generation and assert tokens arrive on the real `Channel`; cancel mid-draft.

`tests/desktop/helpers/model-fixture.ts` currently fetches one GGUF; extend it to fetch the pair.
That is ~2.7 GB — **check `df -h` and say so in the README**, which currently advertises ~532 MB.

- [ ] **Step 2: Extend the dangling-symbol guard**

`scripts/check-llama-shim-symbols.sh` asserts zero undefined and at least one defined `common_chat_*`
/ `pidroid_chat_*` symbol. Add the same two assertions for `llama_rs_mtp_speculative_*`. The trap is
identical (an unreferenced rlib silently dropped from a cdylib, failing only at `dlopen` on device)
and this is the only automated defence against it. The script already runs via the `post*` hooks on
`test:android:build` / `build:apk`.

- [ ] **Step 3: Android coverage**

Extend `tests/android/local-llm-llama.spec.ts` with the drafter path in its `mod.loadModel(...)`
payloads. Then:

```bash
source scripts/android-env.sh && cargo check --target aarch64-linux-android   # ~2 min
npm run test:android:build                                                     # ~10 min, runs the symbol guard
npm run test:android                                                           # emulator
```

**The emulator is expected to be unavailable in this environment (no KVM).** Report BLOCKED for that
layer specifically, having run the two that are not blocked — never report BLOCKED for the toolchain
(`bash scripts/setup-android-env.sh`, `npm run android:init`).

- [ ] **Step 4: Document**

`docs/architecture/local-llm.md` gains an MTP section covering: which entries have a drafter and
why only those (F1/F4); the drafter/target pairing rule and the `general.file_type` trap (F4); the
derived `n_rs_seq` and why Gemma pays nothing (F6); and that the `speculative_decoding` control is
one control across both runtimes (F7).

Update that document's **"What remains unverified (llama.cpp runtime)"** section rather than starting
a parallel list. At minimum it must still say: no MTP speedup has been measured, on any device; and
whichever of Task 1's findings remained unverified.

Add a one-line pointer to this plan from the predecessor plan's Global Constraints, on the
`v1 scope, do not exceed` bullet.

- [ ] **Step 5: Full verification**

```bash
npm test
npm run build
npx playwright test tests/e2e/
npm run test:desktop
cd src-tauri && cargo test -p tauri-plugin-local-llm
source scripts/android-env.sh && cargo check --target aarch64-linux-android
```

- [ ] **Step 6: Commit**

```bash
git add tests/ scripts/ docs/
git commit -m "test(local-llm): MTP round trip on desktop, symbol guard, and docs"
```

---

## What this plan does not claim

- **No speedup, of any size, anywhere.** Nothing has been measured. A low acceptance rate makes
  speculative decoding a net loss, and phone-class CPUs are exactly where that is most likely.
  Task 1 Step 5 records an acceptance rate; that is not a speedup and must not be reported as one.
- **That the Gemma 4 QAT weights load at all.** Neither Gemma GGUF has ever been loaded in this
  project — the two GGUFs on disk here are Qwen3.5-0.8B and SmolLM2-135M. **UNVERIFIED.**
- **That the drafter loads.** Its header was parsed and its architecture confirmed present in the
  vendored loader (F4); it has never been handed to llama.cpp. **UNVERIFIED**, and it is Task 1
  Step 2.
- **That `MtpSpeculative` compiles with contexts from two different models.** Reasoned from
  `LlamaContext`'s field types, not compiled. **UNVERIFIED**, and it is Task 1 Step 3.
- **That `llama_rs_mtp_speculative_*` survives the Android cdylib link.** The identical trap for
  `common_chat_*` cost this project a device-only `dlopen` failure. **UNVERIFIED**, and it is Task 1
  Step 6 plus Task 9 Step 2.
- **That the E4B root drafter alias is byte-identical to its `MTP/…-Q4_0.gguf`.** Confirmed by LFS
  oid for E2B; the E4B oid was not re-checked. **UNVERIFIED** (size matches).
- **Anything at all about on-device behaviour.** No emulator, no KVM, no phone.
