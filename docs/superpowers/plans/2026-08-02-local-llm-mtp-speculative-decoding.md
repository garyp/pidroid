# MTP / Speculative Decoding for the llama.cpp Runtime — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Draft-and-verify decoding on the llama.cpp on-device runtime, behind the
`speculative_decoding` control that already exists end to end. **The primary path is Qwen3.5, whose
MTP head ships bundled inside a single GGUF** — a catalog swap, not a schema change.

**Architecture — two paths, and they are not the same size of job:**

- **Path A (primary, Tasks 1-7) — Qwen3.5, single file.** `unsloth/Qwen3.5-{0.8B,9B}-MTP-GGUF`
  publish the *same* Q4_K_M weights with the MTP head **inside the same file** (F3). Swapping the two
  Qwen catalog rows to those repos is structurally identical to the QAT swap already performed on the
  Gemma entries: change `hfRepo` in two places, re-run the pin script, done. **No multi-artifact
  schema. No downloader change. No Settings download-count change.** The engine work is: derive
  `n_rs_seq` from the drafted-token count for `qwen35` (it is a hardcoded `0` today), honour
  `speculative_decoding` in `LlamaCppEngine::load`, build a second `LlamaContext` over the **same**
  `LlamaModel` with `LlamaContextType::Mtp`, hand both to `llama-cpp-2`'s `MtpSpeculative`, and teach
  the decode loop draft-and-verify.
- **Path B (optional, Tasks B1-B4) — Gemma 4, companion drafter.** Gemma 4's MTP head ships as a
  *separate* `mtp-*.gguf`, so it needs everything Path A does not: a multi-artifact catalog schema, a
  pin script that pins two files per entry, a downloader and Settings UI that track two artifacts per
  slot, and drafter/target pairing validation. **This phase is skippable in its entirety.** Path A
  delivers MTP without any of it.

**Tech Stack:** Rust (`llama-cpp-2` `=0.1.153`'s `speculative` module + `LlamaContextType::Mtp`;
`llama-cpp-sys-2` `=0.1.153`'s `llama_rs_mtp_speculative_*`), Tauri 2 plugin, TypeScript/React,
vitest, Playwright, `npm run test:desktop`, Android NDK + CMake.

**Predecessor plan (read its "Execution status" and "Global Constraints" first):** [`2026-07-31-local-llm-llama-cpp.md`](2026-07-31-local-llm-llama-cpp.md)
**Locked model catalog (read §3, §4 and §10 before Task 2):** [`../decisions/2026-08-01-llama-cpp-model-catalog.md`](../decisions/2026-08-01-llama-cpp-model-catalog.md)
**Version choice (read §10 before Task 4):** [`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md)
**Existing MTP force control:** [`2026-07-31-mtp-force-setting.md`](2026-07-31-mtp-force-setting.md)

---

## Status

**Task 2 is done; every other task is not started.** This document is otherwise still a plan rather
than a record.

**Update 2026-08-03 — Task 2 landed early, out of order, user-directed.** The two Qwen catalog rows now
ship `unsloth/Qwen3.5-{0.8B,9B}-MTP-GGUF`. It was taken **before Task 1's feasibility spike**, which
Task 2's "Interfaces" line names as its input — deliberately, because the swap's value is
*pre-caching*: a device that downloads the model now already holds the artifact MTP will need, so no
re-download is required when the engine work lands. The model is used exactly as before in the
meantime, with the head present and unused. **Task 1 is still owed** — nothing about MTP itself has
been proven by this, and the GO/NO-GO it exists to produce has not been produced.

What landed (Task 2's Steps 1, 2, 3, 5, 6, 7):

- Both `hfRepo` strings changed, in `src/local-llm/catalog.ts` and `scripts/pin-local-models.mjs`'s
  `CATALOG_REPOS`. **The pin script needed no logic change** — confirmed by running it, as Step 1
  predicted.
- `NODE_USE_ENV_PROXY=1 npm run pin-local-models` re-pinned exactly the two Qwen rows, byte-identical
  to F4's table, and is idempotent on re-run. No non-Qwen row moved.
- F4's values were **re-resolved live** against the HF API before writing, and the 0.8B's
  `sha256sum` was checked on the downloaded bytes. All matched.
- **F5's risk was retired, not deferred.** `toolCalling: true` / `thinking: true` re-verified against
  the real MTP artifact via `cargo test -p tauri-plugin-local-llm` with
  `PIDROID_GGUF_TEST_MODEL_TOOLS` — 61 passed, 0 skipped, no flag changed. The template's three
  dropped `raise_exception` guards were traced to `llama/generate.rs`'s `to_chat_messages` and shown
  to be **unreachable** for our prompt assembly (at most one leading `system`, closed role set).
- Stale "532 MB" figures fixed in `tests/desktop/helpers/model-fixture.ts`,
  `tests/desktop/local-llm-llama.spec.ts`, `tests/desktop/README.md`, `docs/dev/test-infrastructure.md`
  and `AGENTS.md` (Step 4 — the plan listed only the first two).
- Catalog decision doc amended (§3 amendment + a superseded-rows note on §10 tier 1).

What Step 3 asked for and did **not** happen: the `npm run test:desktop` round trip. The Rust
model-backed tests exercise the same decode loop, shim and artifact on the host and were run instead;
the desktop suite additionally covers the Tauri-IPC hop, which remains unexercised against this
artifact.

Two things this swap does **not** deliver, recorded so they are not rediscovered as surprises:

1. **Only the 0.8B was verified.** The 9B (5.9 GiB) did not fit in the verification sandbox alongside
   the cargo target dir. Its flags carry by same-publisher/same-conversion inference.
2. **Existing installs keep the stale non-MTP file, silently** — which partly undercuts the
   pre-caching rationale. The on-disk path does not encode the repo, and the boot path re-verifies
   against the hash the file was verified against *last time*, not the catalog's current one.
   `needsRedownload` (the function that would catch it) runs only from the hardware-preference toggle,
   never on boot; the orphan sweep is path/filename-keyed, not hash-keyed; nothing hashes the file at
   load. Full trace in the decision doc's §3 amendment. **Un-fixed.** If pre-caching is to actually pay
   off for existing users, a boot-time "on-disk hash ≠ catalog hash → re-download" reconciliation is
   the missing piece, and it is not in this plan's task list.

**Revised 2026-08-02, second pass.** The first draft of this plan was built on the premise that MTP
requires a **separate drafter companion GGUF**, and therefore that a multi-artifact catalog schema was
the gating change. That premise is **true for Gemma 4 and false for Qwen3.5/3.6** — which is the case
that actually matters. The plan is restructured around the cheap path. See F1-F5 for what overturned
it and "Why this was excluded from v1" for which of the original exclusion reasons survive.

Everything in the "Findings" section *was* verified first-hand while writing this document, on
2026-08-02, in this environment. Everything in the "Tasks" section is a proposal.

---

## Findings this plan rests on — verified 2026-08-02

Each was re-derived from the artifact, the source or the live API, not taken on report. Where a claim
could not be checked here it is marked **UNVERIFIED** and stays that way.

Vendored llama.cpp source root for every `llama.cpp/...` path below:
`/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/llama-cpp-sys-2-0.1.153/llama.cpp/`.
Crate source root for `llama-cpp-{2,sys-2}-0.1.153/...`:
`/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`.

### F1 — the converter bundles the MTP head by default for Qwen3.5/3.6 ✅ CONFIRMED

`convert_hf_to_gguf.py` has **two** MTP flags, and neither is the default:

- `:120-123` — `--mtp`: *"Export **only** the multi-token prediction (MTP) head as a separate GGUF,
  suitable for use as a speculative draft. An 'mtp-' prefix will be added to the output file name."*
- `:124-127` — `--no-mtp`: *"Exclude the multi-token prediction (MTP) head from the converted GGUF.
  Pair with --mtp on a second run to publish trunk and MTP as two files. Note: the split form
  duplicates embeddings, but even though **the bundled default is more space-efficient overall**,
  this allows differing quantization which may be more performant."*
- `:248-261` — the guard: `--mtp`/`--no-mtp` are rejected unless the model class subclasses
  `_Qwen35MtpMixin` or `Step35Model`, with the error *"`--mtp` / `--no-mtp` are only supported for
  Qwen3.5/3.6 and Step3.5 text variants today"* (`:256`).

So for Qwen3.5/3.6 the **default conversion produces one file containing the MTP head**, and the
separate `mtp-*.gguf` form is the opt-in alternative. The first draft of this plan had it exactly
backwards.

### F2 — Qwen3.5 **and** Qwen3.6 both declare MTP, and share one llama.cpp architecture ✅ CONFIRMED

Fetched `https://huggingface.co/<repo>/resolve/main/config.json` (following redirects) for all three:

| repo | `architectures` | `model_type` | `text_config.mtp_num_hidden_layers` | layers × hidden |
|---|---|---|---|---|
| `Qwen/Qwen3.5-0.8B` | `["Qwen3_5ForConditionalGeneration"]` | `qwen3_5` | **1** | 24 × 1024 |
| `Qwen/Qwen3.5-9B` | `["Qwen3_5ForConditionalGeneration"]` | `qwen3_5` | **1** | 32 × 4096 |
| `Qwen/Qwen3.6-27B` | `["Qwen3_5ForConditionalGeneration"]` | `qwen3_5` | **1** | 64 × 5120 |

Qwen3.6 is **not a new architecture** — it converts to GGUF `general.architecture = qwen35` exactly
as 3.5 does, which is what the catalog decision doc §3 already established for a different reason.
Every Qwen model in that family declares an MTP head upstream.

### F3 — an MTP-bundled GGUF is published for **both** our Qwen entries ✅ CONFIRMED, header-parsed

`unsloth/Qwen3.5-0.8B-MTP-GGUF` and `unsloth/Qwen3.5-9B-MTP-GGUF` exist, are public and ungated, and
carry the full quant ladder plus `mmproj-*`. **Neither repo contains any `mtp-*.gguf`** — the head is
inside the weights, per F1.

Verified by HTTP-range-fetching the first 24 MiB of each Q4_K_M and parsing the GGUF header directly
(magic/version/KV/tensor-info), not from a model card:

| | 0.8B non-MTP (shipping) | 0.8B **MTP** | 9B non-MTP (shipping) | 9B **MTP** |
|---|---|---|---|---|
| tensor count | 320 | **335** | 427 | **442** |
| `general.architecture` | `qwen35` | `qwen35` | `qwen35` | `qwen35` |
| `general.file_type` | 15 (`MOSTLY_Q4_K_M`) | 15 | 15 | 15 |
| `qwen35.block_count` | 24 | **25** | 32 | **33** |
| `qwen35.embedding_length` | 1024 | 1024 | 4096 | 4096 |
| `qwen35.nextn_predict_layers` | *absent* | **1** | *absent* | **1** |
| KV count | 46 | 48 | 46 | 48 |
| `nextn.*` tensors | 0 | **4** | 0 | **4** |

The four nextn tensors in each MTP build, name pattern with the block index generalised:

```
blk.N.nextn.eh_proj.weight
blk.N.nextn.enorm.weight
blk.N.nextn.hnorm.weight
blk.N.nextn.shared_head_norm.weight
```

`block_count` grows by exactly one and `nextn_predict_layers = 1`: `hparams.n_layer()` is
`n_layer_all - n_layer_nextn` (`llama.cpp/src/llama-hparams.cpp:269`), so the **trunk is unchanged at
24 / 32 layers** and the MTP block is appended as block 24 / 32.

**Only four of the six possible nextn tensors are present, and that is correct, not a defect.**
`llama.cpp/src/models/qwen35.cpp:116-117` marks `nextn.embed_tokens` and `nextn.shared_head_head`
`TENSOR_NOT_REQUIRED`, and the MTP graph falls back to the trunk's own tensors when they are absent —
`:519` (`layer.nextn.embed_tokens ? … : model.tok_embd`) and `:634` (`layer.nextn.shared_head_head ?
… : model.output`). That fallback *is* F1's "the bundled default is more space-efficient overall":
the bundled form shares the trunk's embeddings instead of duplicating them.

### F4 — the swap's pinned values, and the size delta ✅ CONFIRMED against live Hugging Face

Resolved through the HF API (`/api/models/<repo>` for the revision SHA, `POST
/api/models/<repo>/paths-info/<rev>` for size + `lfs.oid`), then `HEAD`-checked on the pinned
`resolve` URL: both returned `HTTP/2 302` to the CDN with a matching `x-linked-size`.

**`lfs.oid` IS the file's sha256** for huggingface.co's LFS backend, and it is exactly what the pin
script writes into `sha256` — `scripts/pin-local-models.mjs:46-49` documents the caveat and
`:364-381` (`buildGgufPinnedRecord`) does the read. These are not hand-derived values; see the
mechanical check below.

| catalog id | repo | revision SHA | filename | size (bytes) | sha256 |
|---|---|---|---|---|---|
| `qwen3.5-0.8b` | `unsloth/Qwen3.5-0.8B-MTP-GGUF` | `cf8a611f6ed2c2060046219a19f12cd3d5ecd67c` | `Qwen3.5-0.8B-Q4_K_M.gguf` | 549698976 | `ac7c9d7a1b3e3695bb3bd50f8ceaa97f9c93e99ccc3d3d1a620301b6dd6d3d86` |
| `qwen3.5-9b` | `unsloth/Qwen3.5-9B-MTP-GGUF` | `9716a636ee4bddc3fed678220b7a33dd2a4160ae` | `Qwen3.5-9B-Q4_K_M.gguf` | 5868826976 | `e8dd94817e95d6c0939102049d068418269978377b13616c4726235e232841fe` |

```
https://huggingface.co/unsloth/Qwen3.5-0.8B-MTP-GGUF/resolve/cf8a611f6ed2c2060046219a19f12cd3d5ecd67c/Qwen3.5-0.8B-Q4_K_M.gguf
https://huggingface.co/unsloth/Qwen3.5-9B-MTP-GGUF/resolve/9716a636ee4bddc3fed678220b7a33dd2a4160ae/Qwen3.5-9B-Q4_K_M.gguf
```

**Size delta against the non-MTP builds we ship today** (`src/local-llm/catalog-data.json:108-124`):

| entry | today | with MTP | delta |
|---|---|---|---|
| `qwen3.5-0.8b` | 532,517,120 B (0.4959 GiB) | 549,698,976 B (0.5119 GiB) | **+17,181,856 B (+16.4 MiB, +3.23%)** |
| `qwen3.5-9b` | 5,680,522,464 B (5.2904 GiB) | 5,868,826,976 B (5.4658 GiB) | **+188,304,512 B (+179.6 MiB, +3.31%)** |

**The pin script needs no change to produce these rows — proven, not assumed.** The real
`selectGgufSibling` + `buildGgufPinnedRecord` were imported from `scripts/pin-local-models.mjs` and
run against the live tree listing of both MTP repos at `quant: "Q4_K_M"`. They selected
`Qwen3.5-{0.8B,9B}-Q4_K_M.gguf` and emitted records byte-identical to the table above. The existing
`NON_WEIGHT_GGUF_PREFIX_RE` blocklist already skips these repos' `mmproj-*.gguf`, and there is no
`mtp-*.gguf` here to skip.

> **Note for anyone re-running this:** Node's built-in `fetch` ignores `HTTPS_PROXY` in this sandbox
> and returns **403** from huggingface.co. `NODE_USE_ENV_PROXY=1` fixes it (verified: 403 → 200 on
> the same URL). Plain `curl` works either way. Prefix the pin script accordingly.

### F5 — the swap also changes the chat template, so `toolCalling`/`thinking` must be re-verified ⚠️ REAL RISK

The catalog's `toolCalling: true` and `thinking: true` flags on both Qwen rows
(`src/local-llm/catalog.ts:341-355`, `:357-367`) were established against the **non-MTP** artifact and
its embedded template. They do not automatically carry.

Extracted `tokenizer.chat_template` from all four headers and diffed:

| | 0.8B | 9B |
|---|---|---|
| non-MTP template length | 7,816 chars | 7,816 chars |
| MTP template length | **7,991 chars** | **7,992 chars** |
| identical? | **no** | **no** |

Both templates still contain `tool_call`, `tools`, `<think>`, `</think>` and `enable_thinking`, so
the *families* the scanners key on are unchanged. But the diff is behavioural, not cosmetic — the MTP
build's template:

- merges up to **two** leading `system`/`developer` messages into one rendered system block (new
  `num_sys` / `merged_system` preamble), where the old one handled exactly one `system` message;
- **removes three `raise_exception` guards** that the old template had: *"No user query found in
  messages."*, *"System message must be at the beginning."*, and *"Unexpected message role."*;
- skips `system`/`developer` messages inside the main message loop rather than erroring on them.

Also new in both MTP builds: `tokenizer.ggml.add_bos_token = false` (absent in the non-MTP builds).

**Attribution, stated honestly:** this is a **repo-revision skew, not an effect of the MTP head.** The
non-MTP repos have not been touched since `lastModified 2026-03-02` (and we are pinned at their
current `main`), while the MTP repos are `lastModified 2026-05-16`. The swap carries a newer
publisher template along with the MTP head. That makes it *more* important to re-check, not less —
it is an uncontrolled change riding along with a controlled one.

### F6 — the engine loads a bundled MTP head for `qwen35`, and gates the MTP context on it ✅ CONFIRMED

- `llama.cpp/src/models/qwen35.cpp:16` reads `LLM_KV_NEXTN_PREDICT_LAYERS` into
  `hparams.n_layer_nextn` (KV name `%s.nextn_predict_layers`, `src/llama-arch.cpp:198`).
- `qwen35.cpp:96-118` (`load_block_mtp`) creates the nextn tensors; `:123-126` runs it
  unconditionally for every block in `[n_layer, n_layer_all)`.
- `qwen35.cpp:129-133` dispatches `LLM_GRAPH_TYPE_DECODER_MTP` to `graph_mtp`; the draft head itself
  is `:485-...`, asserting `layer.nextn.eh_proj` exists (`:499`).
- `qwen35moe.cpp` is the MoE analogue (not in our catalog).
- **The gate that makes a wrong artifact fail loudly:** `src/llama-context.cpp:3462-3466` —
  `llama_init_from_model` **returns `nullptr`** with `"context type MTP requested but model doesn't
  contain MTP layers"` when `ctx_type == LLAMA_CONTEXT_TYPE_MTP && hparams.n_layer_nextn == 0`. On the
  Rust side that surfaces as `LlamaContextLoadError::NullReturn`. So "user forced MTP on, artifact has
  no head" is a clean, detectable failure at context creation — not a silent downgrade and not
  garbage output.
- `qwen35.cpp:40-41` additionally supports an **MTP-only** GGUF (`mtp_only`, set when
  `nextn_predict_layers > 0` and `blk.0.attn_norm.weight` is absent), i.e. the F1 split form would
  also load. We do not need it.

### F7 — for `qwen35` the draft context is over the **same model**, and its KV is one layer ✅ CONFIRMED

This is the finding that collapses most of the first draft's Rust risk.

- **`ctx_other` is ignored for `qwen35`.** `src/llama-context.cpp:88` sets `cparams.ctx_other =
  nullptr` unconditionally, and `:91-97` overwrites it **only** `if (model.arch ==
  LLM_ARCH_GEMMA4_ASSISTANT)` (where a null `ctx_other` is a hard `throw`). Passing
  `new_context_with_ctx_other` for a Qwen target is therefore harmless and pointless: a plain
  `new_context(backend, params.with_ctx_type(Mtp))` over the **same `LlamaModel`** is what Path A
  needs.
- **Consequence: both `LlamaContext`s borrow one `LlamaModel`,** so `MtpSpeculative<'model>`'s single
  lifetime parameter is satisfied trivially. The first draft's F5 constraint 2 ("two contexts from two
  different models must unify at the shorter lifetime — reasoned, not compiled") **does not arise on
  Path A at all.** It returns only on Path B.
- **The MTP context's memory is small.** `src/llama-model.cpp:2040-2043` defines
  `mtp_on_hybrid_qwen35 = (ctx_type == LLAMA_CONTEXT_TYPE_MTP && (arch == QWEN35 || arch ==
  QWEN35MOE))`; `:2055` excludes it from the hybrid wrapper (the MTP block is dense-attention only)
  and `:2136-2138` filters its KV cache to `il >= hparams.n_layer()` — **the single nextn layer**, not
  all 25 / 33. It is a plain attention KV cache over one block.
- **`common_speculative` notices the difference.** `llama.cpp/common/speculative.cpp:498` —
  `is_mem_shared = llama_get_ctx_other(ctx_dft) == ctx_tgt;` This is **true for Gemma 4** (shared
  memory) and **false for Qwen3.5** (its own memory). Three code paths branch on it (`:540`, `:584`,
  `:727`). Path A exercises the `false` branch; Path B the `true` branch. **They are not the same
  code path, and a Path A GO does not certify Path B.**
- `speculative.cpp:451-453` asserts `llama_model_n_embd_out(ctx_dft's model) ==
  llama_model_n_embd(ctx_tgt's model)`. Same model on Path A, so trivially satisfied.

### F8 — `n_rs_seq` is needed exactly here, and nowhere else in our catalog ✅ CONFIRMED

- `src/llama-arch.cpp:895-903` — `llm_arch_supports_rs_rollback` returns `true` for
  **`LLM_ARCH_QWEN35` and `LLM_ARCH_QWEN35MOE` only**.
- `src/llama-context.cpp:54-59` clamps a requested `n_rs_seq` to 0 for every other architecture, with
  a debug log. Gemma 4 and SmolLM2 pay nothing at any value.
- `llama.cpp/common/common.h:364-370` — `need_n_rs_seq()` returns `draft.n_max` when the speculator
  type set contains `COMMON_SPECULATIVE_TYPE_DRAFT_MTP`, and `0` otherwise. `common.h:303` —
  `int32_t n_max = 3;`

`src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs:101` is `N_RS_SEQ = 0` today, and the
80-line doc comment above it (and the version-choice decision doc's §10.4 amendment) already
prescribes the fix: **derive it from the load request, never restore a constant.** Task 4 does exactly
that. This is where the zeroed knob earns its keep.

**The cost this now buys, from the measurement recorded in
[`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md) §10.1**
(`CPU RS buffer size` = `(1 + n_rs_seq) × per-snapshot`; per-snapshot **19.27 MiB** on the 0.8B and
**50.3 MiB** on the 9B, the latter from the predecessor plan's `:185-186`):

| entry | today (`n_rs_seq = 0`) | at `n_rs_seq = 3` (llama.cpp's `n_max` default) | delta |
|---|---|---|---|
| `qwen3.5-0.8b` | 19.27 MiB | 77.08 MiB | **+57.81 MiB** |
| `qwen3.5-9b` | 50.30 MiB | 201.20 MiB | **+150.90 MiB** |

That was dead weight when it was set to 2 for prefix reuse that never fired. On Path A it is a real,
justified cost — **charged only when a drafter is actually active**, which is why it must be derived
per load and not restored as a constant.

### F9 — the Rust facade already exposes MTP; there is no shim to write ✅ CONFIRMED

(Carried forward from the first draft, re-checked.)

- `llama-cpp-sys-2-0.1.153/wrapper_common.cpp:153-340` implements a complete C surface over
  `common_speculative_*`: `llama_rs_mtp_speculative_{init,free,begin,process,draft,accept}`. `init`
  (`:189-217`) sets `params.types = { COMMON_SPECULATIVE_TYPE_DRAFT_MTP }`, `draft.ctx_tgt`,
  `draft.ctx_dft`, `n_max`, `n_min`, `p_min`, and calls `common_speculative_init(params, 1)`.
  Declared in `wrapper_common.h:63-95`.
- `llama-cpp-sys-2-0.1.153/build.rs:564-575` compiles `wrapper_common.cpp` under the `common` feature
  — **a default feature this plugin already enables** for the chat shim's sake
  (`src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml:41-47`).
- `llama-cpp-2-0.1.153/src/speculative.rs` — `MtpSpeculative<'model>` (`:53`) with
  `new` (`:68`), `target_context{,_mut}` (`:100`, `:105`), `draft_context_mut` (`:110`),
  `begin` (`:119`), `process` (`:138`), `draft` (`:154`), `accept` (`:192`), plus
  `MtpSpeculativeParams { n_max, n_min, p_min }` (`:12`, defaults `3 / 0 / 0.0`) and
  `MtpSpeculativeError` (`:33`).
- `llama-cpp-2-0.1.153/src/model.rs:828-841` — `new_context_with_ctx_other`, whose doc comment names
  `LLM_ARCH_GEMMA4_ASSISTANT` as the reason it exists. **Path A does not need it** (F7).
- `llama-cpp-2-0.1.153/src/context/params.rs` — `LlamaContextType::Mtp` ⇄
  `LLAMA_CONTEXT_TYPE_MTP` (`llama.cpp/include/llama.h:203`), settable on `LlamaContextParams`.

Two constraints that still come with it:

1. `MtpSpeculative::new` **takes ownership** of both `LlamaContext<'model>` values
   (`speculative.rs:53-58`). Our context lives inside a `self_cell` (`llama/context.rs:108-116`), so
   this is a real structural change to the engine's slot, not a drop-in call. **It is the main Rust
   risk left on Path A**, and it is Task 1's job.
2. The wrapper hardcodes sequence 0 (`LLAMA_RS_MTP_SEQ_ID`, `wrapper_common.cpp:162`) and
   `common_speculative_init(params, 1)`. Fine for our single-sequence engine; a blocker if we ever
   batch.

### F10 — the `speculative_decoding` surface is already plumbed end to end ✅ CONFIRMED

Reuse this. Do not add a parallel control.

| layer | where |
|---|---|
| Pi RPC command | `src/pi-rpc/types.ts:141` — `{ type: "set_local_llm_speculative_decoding"; mode: "auto" \| "on" \| "off" }` |
| RPC client | `src/pi-rpc/client.ts:303` |
| RPC server | `src/agent/pi-rpc-server.ts:1371` |
| worker-side state | `src/extensions-default/local-model-provider.ts:188-204` (`SpeculativeDecodingMode`, get/set) |
| sent on load | `src/extensions-default/local-model-provider.ts:472`, `:517` |
| Settings control | `src/ui/LocalModelSection.tsx:516-524`, `:1317-1319` ("Speculative decoding (MTP)") |
| guest-js | `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts:70-80` — `speculativeDecoding?: "auto" \| "on" \| "off"` |
| Rust request | `src-tauri/plugins/tauri-plugin-local-llm/src/models.rs:15` — `pub speculative_decoding: Option<String>` |
| Rust capability | `models.rs:62`, `:167-170` — `supports_speculative_decoding: Option<bool>` on `LoadModelResponse` and `StatusResponse` |
| unsupported-marker UX | `local-model-provider.ts:266` (`MTP_UNSUPPORTED_MARKER`), `:275` (`MTP_UNSUPPORTED_MESSAGE`) |

`LlamaCppEngine::load` (`src/llama_cpp_engine.rs:275`) never reads `req.speculative_decoding`, and
returns `supports_speculative_decoding: None` at `:332` and `:451` with a comment saying llama.cpp
"has no MTP head introspection to report". Only `LiteRtLmEngine` forwards it
(`src/litertlm_engine.rs:44`, `:76`).

Note the existing `MTP_UNSUPPORTED_MESSAGE` copy is worded per-**model** ("This model doesn't support
MTP…"), which is already the right shape for Path A — see Task 6.

### F11 — Path B: Gemma 4's companion drafter (demoted, kept for reference) ✅ CONFIRMED, first-hand

`src/local-llm/catalog.ts:369` and `:414` ship `gemma-4-e2b-it-gguf` / `gemma-4-e4b-it-gguf` against
`unsloth/gemma-4-E{2,4}B-it-qat-GGUF` (the QAT swap in the catalog decision doc §5's 2026-08-01
amendment). Both repos carry a drafter. Downloaded and parsed both:

| | `mtp-gemma-4-E2B-it.gguf` | `mtp-gemma-4-E4B-it.gguf` |
|---|---|---|
| size (bytes) | 59,235,648 | 59,678,016 |
| `general.architecture` | **`gemma4-assistant`** | **`gemma4-assistant`** |
| `general.name` | `E2B Assistant` | `E4B Assistant` |
| `general.size_label` | `77M` | `78M` |
| tensor count | 49 | 49 |
| `…nextn_predict_layers` | 4 | 4 |
| `…block_count` | 4 | 4 |
| `…embedding_length` | 256 | 256 |
| **`…embedding_length_out`** | **1536** | **2560** |
| `…attention.shared_kv_layers` | 4 | 4 |

`embedding_length_out` is the pairing key: it is the *target's* hidden size and matches
`gemma4.embedding_length` for the paired weights exactly (1536 for E2B, 2560 for E4B — catalog
decision doc §4). **A drafter is bound to one specific weights file, not to a family.**

The engine knows the architecture: `src/llama-arch.cpp:60` registers `{ LLM_ARCH_GEMMA4_ASSISTANT,
"gemma4-assistant" }`; `src/llama-model.cpp:142-143` constructs `llama_model_gemma4_assistant`;
`src/models/gemma4-assistant.cpp:14-15` reads `nextn_predict_layers`; `src/llama-context.cpp:91-97`
**throws** unless `ctx_other` is set for this arch; `src/llama-model.cpp:2151-2160` shares the
drafter's KV layers with the target's.

Byte-identity of the root alias to `MTP/mtp-gemma-4-E2B-it-Q4_0.gguf` is CONFIRMED for E2B by LFS oid
(`586f2460b909008640981ec34060aa864e03c144fbabfb3173c4335087e4aae0`, size 59,235,648 on both). The
E4B alias's size matches the decision doc; its oid was **not** re-checked — **UNVERIFIED**.

**Trap, not recorded anywhere else:** the drafter declares `general.file_type = 32` (`MOSTLY_BF16`)
while actually being the Q4_0 build (same oid as `MTP/…-Q4_0.gguf`; 59 MB against the real BF16
variant's 170,212,672 B). **Never validate a drafter by `general.file_type`.** Validate by
`general.architecture == "gemma4-assistant"` and by `embedding_length_out == target's
embedding_length`.

### F12 — an MTP round trip is testable off-device ✅ CONFIRMED

`npm run test:desktop` (`package.json:27-29`) builds the real Tauri binary and drives it under
WebDriver against a **real `LlamaCppEngine` over real Tauri IPC** — the only suite that does so
without a device, because `desktop.rs` builds a real llama.cpp engine while `Runtime::LitertLm`
returns `UNSUPPORTED_PLATFORM` there. `tests/desktop/local-llm-llama.spec.ts` already covers load,
streaming, cancel, and the LiteRT-LM rejection.

Its fixture (`tests/desktop/helpers/model-fixture.ts:43`) downloads **the shipping catalog entry's own
GGUF** from `entry.url`, so Task 2's swap changes what it fetches automatically — the download grows
by 16.4 MiB (F4) and the "532 MB" figures in that file's comment and in
`tests/desktop/local-llm-llama.spec.ts:15` go stale. Fix them in Task 2, not later.

**There is still no Android emulator in this environment (no KVM).** `npm run test:android` remains
BLOCKED here. `cargo check --target aarch64-linux-android` (~2 min) and `npm run test:android:build`
(~10 min) are **not** blocked and must still be run.

### F13 — Qwen3.6 is a future catalog candidate, not work ✅ CONFIRMED

Per F2, Qwen3.6 is the same `qwen35` architecture and declares MTP, so it would load on the pinned
llama.cpp with no vendoring change and would be MTP-capable the same way. **It is out on size, not on
architecture** — exactly the finding the catalog decision doc §3 already recorded. Re-checked live
today: `https://huggingface.co/api/models?author=Qwen&search=Qwen3.6` returns exactly four repos —
`Qwen3.6-27B`, `Qwen3.6-27B-FP8`, `Qwen3.6-35B-A3B`, `Qwen3.6-35B-A3B-FP8`. **27B dense is the entry
point**; there is nothing phone-sized.

**Record it and move on.** If Qwen ships a 3.6 at or below ~9B, it becomes a drop-in catalog
candidate: same arch, same MTP wiring, same `n_rs_seq` derivation, no new code. Nothing in this plan
should be built "for Qwen3.6"; it is a note for whoever revisits the catalog.

---

## Why this was excluded from llama.cpp v1 — and which reasons survive

The predecessor plan's Global Constraints say, verbatim: *"v1 scope, do not exceed: text-only (no
`mtmd`), single-file quants only (no multi-part GGUF), no speculative decoding."*
Four reasons were given at the time. **Recorded here with the corrections, so nobody re-litigates in
either direction.**

1. **"Not possible for Qwen at all."** ❌ **Wrong as stated; the true reason is narrower.** It was
   never about the engine (F6) and it was never about the family (F1, F2 — every Qwen3.5/3.6 declares
   an MTP head, and the converter bundles it by default). The true reason is **the specific artifact
   we happened to pin**: `unsloth/Qwen3.5-*-GGUF` are `--no-mtp` builds with 320 / 427 tensors and no
   `nextn_predict_layers` (F3). The MTP-bundled build of the *same* weights was published in a sibling
   repo, and we did not look for it. That is a search miss, not a capability gap.
2. **"Possible for Gemma, blocked by the single-file constraint."** ✅ **Still true — and now clearly
   optional.** The Gemma drafter is real, is 59 MB, and does need the multi-artifact schema (F11).
   That work is Path B and can be skipped entirely.
3. **"The facade does not expose the API."** ❌ **Wrong.** `llama-cpp-2 0.1.153` ships
   `MtpSpeculative`, and `llama-cpp-sys-2 0.1.153` ships the `llama_rs_mtp_speculative_*` C surface
   under the `common` feature we already enable (F9). **No shim is needed.** This was the largest
   single item in the imagined cost of this work and it does not exist.
4. **`n_rs_seq`'s RAM cost.** ✅ **Still true, and it lands squarely on Path A.** Qwen3.5 is the only
   architecture in our catalog that can use it (F8). Path A is the case that pays: +57.81 MiB on the
   0.8B, +150.90 MiB on the 9B at `n_max = 3`. Gemma pays nothing at any setting.

**What genuinely survives as a reason:** (a) no MTP head in the artifact we happened to pick, and
(b) v1 scope discipline — the predecessor plan drew a line and held it, which was correct at the time.

**One more, historical:** the abandoned `=0.1.146` pin *also* foreclosed this — its
`llama_memory_recurrent::seq_rm` returns `false` for any partial truncation, so it can never roll a
recurrent state back at any setting. Lifting the pin to `0.1.153` removed **that** obstacle. It did
not, by itself, make MTP reachable; reason (a) did that.

---

## Global Constraints

- **Path A first, and Path A alone is a complete, shippable outcome.** Do not start Path B to "finish
  the feature". Tasks 1-7 deliver MTP on the entries the user asked about. B1-B4 are a separate
  decision with their own cost.
- **Path A is a catalog *swap*, not a schema change.** If you find yourself editing
  `LocalModelEntry`, `orphan-sweep.ts`, `scripts/pin-local-models.mjs`'s selectors, or
  `LocalModelSection.tsx`'s download bookkeeping during Tasks 1-7, **stop** — you have wandered into
  Path B. The only Path A change to the TS data layer is two `hfRepo` strings and the regenerated
  `catalog-data.json` (F4).
- **Reuse the existing `speculative_decoding` surface (F10). Do not add a parallel one.** The
  `"auto" | "on" | "off"` selector, its Settings control, its Pi RPC command and the
  `supports_speculative_decoding` capability field all exist and are already wired from the UI into
  `LoadModelRequest`. If you find yourself adding a new mode string, stop.
- **Do not write a `common_speculative_*` C++ shim.** F9. If a needed entry point genuinely is not
  reachable through `llama-cpp-2::speculative` + `llama_cpp_sys_2`, that is a Task 1 finding to
  escalate, not a green light to start a second shim — and if one is ever justified, it follows
  `shim/chat_shim.h`'s single `char **` out-param convention with `pidroid_chat_string_free`.
- **`n_rs_seq` is *derived*, never a restored constant.** F8. It is `draft_max_tokens` when a drafter
  is active and `0` otherwise; llama.cpp clamps it to 0 for every non-Qwen3.5 arch anyway.
  `context.rs:101`'s doc comment is the specification; follow it and keep it.
- **No performance claim may be made without a measurement.** No MTP speedup has been measured in
  this project, on any device, at any time. Do not write "faster" into a doc, a comment, a Settings
  string or a commit message without a number and the command that produced it. A correct MTP
  implementation can be *slower* than plain decoding when the acceptance rate is low.
- **Path A and Path B are different llama.cpp code paths.** `is_mem_shared` (F7) is `false` for Qwen
  and `true` for Gemma, and three call sites branch on it. A Path A GO does not certify Path B; if
  Path B is ever attempted, it needs its own spike.
- **Never validate an artifact's MTP capability by `general.file_type`** (F11's trap). For Path A the
  discriminator is `<arch>.nextn_predict_layers > 0`; llama.cpp itself enforces it at context creation
  (F6).
- **Existing catalog entries' on-disk weights path must not move.** `models/<id>/<soc>/model.gguf` is
  a primary key three ways over. The Path A swap changes the *URL and hash* behind that path, which
  the existing download/verify machinery already handles (it is exactly what the Gemma QAT swap did).
- **Android build requires `source scripts/android-env.sh`** chained into the same shell command;
  Bash tool calls do not persist shell state.
- **Every Rust change must pass `cargo check --target aarch64-linux-android`**, not just a host check.
- **Never modify** `src/agent/local-llm/event-adapter.ts` or `src/agent/local-llm/request-mapping.ts`.
  MTP is invisible to the wire event union: drafted-then-accepted tokens are emitted as ordinary
  tokens. If you believe you need to touch either file, stop and escalate.

---

## File Structure

### Path A (Tasks 1-7)

**Created:**
- `docs/superpowers/decisions/<date>-mtp-feasibility-spike.md` — Task 1's gate result
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/speculate.rs` — `MtpSpeculative` ownership + draft-and-verify step
- `tests/desktop/local-llm-mtp.spec.ts` — real-engine MTP round trip over real Tauri IPC
- `tests/e2e/local-model-speculative-journey.spec.ts` — Settings→Chat journey for the control

**Modified:**
- `src/local-llm/catalog.ts` — two `hfRepo` strings (`:343`, `:359`); `toolCalling`/`thinking` comments re-grounded
- `src/local-llm/catalog-data.json` — regenerated (two rows)
- `scripts/pin-local-models.mjs` — two `hfRepo` strings in `CATALOG_REPOS` (`:90`, `:91`). **No logic change** (F4)
- `tests/local-llm-catalog.test.ts`, `tests/pin-local-models.test.ts` — the pinned expectations they assert
- `tests/desktop/helpers/model-fixture.ts`, `tests/desktop/local-llm-llama.spec.ts` — stale "532 MB" figures
- `src-tauri/plugins/tauri-plugin-local-llm/src/models.rs` — `draft_max_tokens`
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama_cpp_engine.rs` — honour `speculative_decoding`, build the MTP context, report the capability
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs` — derived `n_rs_seq`, second context in the slot
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/generate.rs` — draft-and-verify decode loop
- `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts` — `draftMaxTokens`
- `src/extensions-default/local-model-provider.ts` — send `draftMaxTokens`; per-entry capability copy
- `src/ui/LocalModelSection.tsx` — control copy/enablement truth for llama-cpp
- `scripts/check-llama-shim-symbols.sh` — extend the dangling-symbol guard to `llama_rs_mtp_speculative_*`
- `docs/architecture/local-llm.md` — MTP section

### Path B (Tasks B1-B4, optional)

**Created:** `src-tauri/plugins/tauri-plugin-local-llm/src/llama/drafter.rs`,
`tests/local-llm-multi-artifact.test.ts`
**Modified additionally:** `src/local-llm/catalog.ts` (schema), `src/local-llm/orphan-sweep.ts`,
`scripts/pin-local-models.mjs` (drafter selector), `src/ui/LocalModelSection.tsx` (two-artifact
download state), `src/extensions-default/local-model-provider.ts` (drafter path),
`src-tauri/plugins/tauri-plugin-local-llm/src/models.rs` (`drafter_path`)

---

# Path A — Qwen3.5, single file

### Task 1: Feasibility spike — prove the loop on the host before touching product code

**First, and it is a gate.** This task produces **no product code**. Its deliverable is a decision
document and a throwaway host binary. Three of Path A's premises are structural claims about the
pinned crates that have never been compiled, and if any fails, Tasks 2-7 are wrong in shape.

**Files:**
- Create: `docs/superpowers/decisions/<date>-mtp-feasibility-spike.md`
- Create (throwaway, delete before commit or keep behind `#[cfg(test)]` + env gate): a host test or
  example under `src-tauri/plugins/tauri-plugin-local-llm/`

**Interfaces:**
- Consumes: `llama-cpp-2 = "=0.1.153"`'s `speculative`, `context::params::LlamaContextType::Mtp`
- Produces: a GO / NO-GO ruling, and for GO the exact call sequence Tasks 4-5 implement

- [ ] **Step 1: Fetch the artifact — one file, not two**

```bash
df -h ~   # llama.cpp's CMake tree is large and this repo has filled a volume before
curl -L --fail --retry 5 -C - -o ~/.cache/pidroid-test-models/Qwen3.5-0.8B-Q4_K_M-MTP.gguf \
  https://huggingface.co/unsloth/Qwen3.5-0.8B-MTP-GGUF/resolve/cf8a611f6ed2c2060046219a19f12cd3d5ecd67c/Qwen3.5-0.8B-Q4_K_M.gguf
echo "ac7c9d7a1b3e3695bb3bd50f8ceaa97f9c93e99ccc3d3d1a620301b6dd6d3d86  Qwen3.5-0.8B-Q4_K_M-MTP.gguf" | sha256sum -c -
```

549,698,976 B (F4). Keep the existing non-MTP `Qwen3.5-0.8B-Q4_K_M.gguf` alongside it — Step 5 needs
both, and Step 2's negative case needs the non-MTP one.

- [ ] **Step 2: Confirm the head is there, and that its absence fails cleanly**

Load the MTP GGUF with the existing `Model::load` and assert llama.cpp logs `n_layer_nextn = 1` (or
equivalent). Then build an MTP context — `new_context(backend, params.with_ctx_type(Mtp))` — over the
**same model**, and assert it succeeds.

Then repeat against the **non-MTP** GGUF and assert `llama_init_from_model` returns null, surfacing as
`LlamaContextLoadError::NullReturn` with llama.cpp's `"context type MTP requested but model doesn't
contain MTP layers"` in the log (F6, `llama-context.cpp:3462-3466`). **Record the exact Rust error
value** — Task 4 maps it to the user-facing "this model has no MTP head" message and must not invent
its own detection.

**Do not use `new_context_with_ctx_other` here.** F7: `ctx_other` is discarded for `qwen35`.

- [ ] **Step 3: Own two contexts over one model**

Build the target context as today and the MTP context per Step 2, then
`MtpSpeculative::new(target, draft, MtpSpeculativeParams { n_max: 3, n_min: 0, p_min: 0.0 })`.

Both contexts borrow the same `LlamaModel`, so the lifetime unifies trivially (F7) — **the risk here
is ownership, not lifetimes.** `MtpSpeculative` consumes both `LlamaContext` values, while
`llama/context.rs:108-116`'s `self_cell` currently holds exactly one dependent. Work out and
**record** which shape Task 4 should use: a `self_cell` with a two-field dependent, a `self_cell`
whose dependent is the `MtpSpeculative` itself, or something else. That decision propagates straight
into Task 4.

Also set `n_rs_seq = 3` on the **target** context params and confirm llama.cpp's
`llama_context: n_rs_seq` log line reports `3` (not clamped) and that `CPU RS buffer size` is
4 × 19.27 MiB ≈ 77 MiB (F8). If it clamps, something about the arch detection is wrong and Task 4's
derivation is built on sand.

- [ ] **Step 4: Drive one draft-and-verify cycle**

`begin(prompt_tokens)` → decode the prompt on the target → `process(&batch)` →
`draft(n_past, id_last, prompt_tokens)` → decode the drafted tokens against the target →
`accept(n_accepted)`.

Read `wrapper_common.cpp:268-340` before writing this — `draft` maps
`LLAMA_RS_STATUS_ALLOCATION_FAILED` to `MtpSpeculativeError::DraftOverflow` and the out-param
convention is `(ptr, cap, &mut out_len)`.

Assert it returns tokens and that the accepted-prefix rule is what you think it is.

- [ ] **Step 5: Prove correctness, not just liveness**

The correctness risk of speculative decoding is that it changes the output. Greedy sampling makes this
checkable: **at temperature 0 / greedy sampling, the MTP-accelerated output must be token-for-token
identical to the same prompt decoded without MTP**, on the same MTP GGUF with the speculator disabled.
Run both, diff the token id sequences, record the result. A mismatch is a NO-GO or a bug, never "close
enough".

Also record the acceptance rate observed. **Do not convert it into a speedup claim** — a spike on a
desktop CPU says nothing about a phone.

- [ ] **Step 6: Check the cdylib link**

The `common_chat_*` dangling-symbol trap (`scripts/check-llama-shim-symbols.sh`) applies verbatim to
`llama_rs_mtp_speculative_*`: rustc applies no `-Wl,--no-undefined` to a cdylib, so an unreferenced
rlib is silently dropped and the failure surfaces as a `dlopen` error on device. Build a release
cdylib for `aarch64-linux-android` and `llvm-nm` it. Record whether the symbols are defined.
**UNVERIFIED today** — nothing in this repo has ever linked them.

- [ ] **Step 7: Write the decision doc, and rule**

Record every command run, every version, and each of Steps 2-6 as PASS/FAIL. End with an explicit
**GO** or **NO-GO**.

**If Task 1 says NO-GO**, do not proceed to Task 2. Two fallbacks, in order of preference:

1. **n-gram speculators.** `llama.cpp/common/speculative.cpp:1382` — `static_assert(
   COMMON_SPECULATIVE_TYPE_COUNT == 9)`; five of the nine (`NGRAM_SIMPLE`, `NGRAM_CACHE`,
   `NGRAM_MAP_K`, `NGRAM_MAP_K4V`, `NGRAM_MOD`) need **no draft model, no MTP head and no catalog
   change at all** — and `need_n_rs_seq()` returns 0 for them (F8), so no snapshot RAM either. A
   different and much smaller plan.
2. **Path B**, if the failure is specific to the `is_mem_shared == false` path (F7). Expensive; see
   its own section.

Say which, in the doc, rather than improvising.

- [ ] **Step 8: Verify and commit**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Expected: PASS both, with the existing 57+ tests still green and no product-code diff.

```bash
git add docs/superpowers/decisions/
git commit -m "docs(local-llm): MTP feasibility spike result"
```

---

### Task 2: Swap the two Qwen catalog rows to the MTP-bundled repos

> **DONE 2026-08-03**, ahead of Task 1 and independently of it — see the Status section for what
> landed, what was substituted for Step 3's desktop round trip, and the two gaps it left. Steps 1, 2,
> 3, 5, 6, 7 complete; Step 4 complete and widened beyond the two files listed. The step text below is
> the original proposal, kept as written.

Pure data + test-expectation churn. **No schema change, no selector change, no downloader change.**
This is the same shape as the 2026-08-01 Gemma QAT swap (catalog decision doc §5's amendment): change
`hfRepo`, re-pin, update the tests that assert the pinned values.

**Files:**
- Modify: `src/local-llm/catalog.ts` (`:343`, `:359`)
- Modify: `scripts/pin-local-models.mjs` (`CATALOG_REPOS`, `:90`, `:91`)
- Modify: `src/local-llm/catalog-data.json` (regenerated)
- Modify: `tests/local-llm-catalog.test.ts` (`:338`, `:347`, `:356`, `:365`), `tests/pin-local-models.test.ts` (`:106`, `:117`, `:141`, `:162`)
- Modify: `tests/desktop/helpers/model-fixture.ts:43`, `tests/desktop/local-llm-llama.spec.ts:15` (stale size comments)
- Modify: `docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md` — a **dated amendment** to §3/§10, in the same style as §5's QAT amendment

**Interfaces:**
- Consumes: Task 1's GO; F4's pinned values
- Produces: `catalog-data.json`'s two Qwen rows pointing at the `-MTP-GGUF` repos, with the F4 sizes and hashes

- [x] **Step 1: Change the two repo strings**

`unsloth/Qwen3.5-0.8B-GGUF` → `unsloth/Qwen3.5-0.8B-MTP-GGUF` and
`unsloth/Qwen3.5-9B-GGUF` → `unsloth/Qwen3.5-9B-MTP-GGUF`, in **both** `catalog.ts` and
`pin-local-models.mjs`'s `CATALOG_REPOS` (`tests/local-llm-catalog.test.ts` cross-checks that these
two lists stay in sync, so changing one alone goes red — that is the guard working).

`quant` stays `"Q4_K_M"`. `requiresHfToken` stays `false` (both repos are public — F4 `HEAD`-checked).

- [x] **Step 2: Re-pin and diff**

```bash
NODE_USE_ENV_PROXY=1 node scripts/pin-local-models.mjs   # see F4's proxy note
git diff src/local-llm/catalog-data.json
```

Expected: **exactly two** rows change, and each must land on F4's values verbatim —

| id | revision | sizeBytes | sha256 |
|---|---|---|---|
| `qwen3.5-0.8b` | `cf8a611f6ed2c2060046219a19f12cd3d5ecd67c` | 549698976 | `ac7c9d7a…dd6d3d86` |
| `qwen3.5-9b` | `9716a636ee4bddc3fed678220b7a33dd2a4160ae` | 5868826976 | `e8dd9481…232841fe` |

**If the pin script produces anything else, stop.** Either the publisher moved the repo since
2026-08-02 (in which case re-derive and update F4's table with the new values and a dated note) or the
selector picked the wrong file. Do not "accept the rebase".

Any change to a **non-Qwen** row is a bug, not an acceptable side effect.

- [x] **Step 3: Re-verify tool calling and thinking against the new artifact (F5)**

The `toolCalling: true` / `thinking: true` flags were established against the non-MTP artifact and the
template is **not** the same file (F5). This step is the reason this task is not a one-line diff.

- Extract `tokenizer.chat_template` from the newly pinned GGUF (range-fetch the header; ~24 MiB is
  enough for the 0.8B) and confirm it still emits `<tool_call>`-delimited calls and
  `<think>`/`</think>` with `enable_thinking`.
- Drive a **real** tool call and a **real** thinking turn through the engine. `npm run test:desktop`
  is the layer that can do this without a device (F12); `tests/desktop/local-llm-llama.spec.ts`
  already loads the shipping Qwen entry.
- Pay specific attention to the three **removed** `raise_exception` guards (F5): a template that no
  longer throws on an out-of-order or unexpected-role message will silently render something
  different instead. If PiDroid ever sends two leading system messages, the new template merges them
  where the old one threw — confirm which behaviour our prompt assembly actually relies on.
- If either flag turns out to be wrong on the new artifact, **change the flag and say so in the
  amendment** (Step 5). Do not leave a flag asserting something unverified.

- [x] **Step 4: Fix the stale desktop-suite figures**

`tests/desktop/helpers/model-fixture.ts:43` and `tests/desktop/local-llm-llama.spec.ts:15` both say
"532 MB". The fixture derives its URL from the catalog entry, so it now fetches 549,698,976 B
(0.51 GiB). Update both comments and `tests/desktop/README.md`'s "~532 MB GGUF" line.

- [x] **Step 5: Amend the catalog decision doc**

Add a dated amendment to `docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md`, in the
style of §5's QAT amendment (annotate, do not retract). It must record: that the swap is to the
MTP-bundled build of the *same* weights at the *same* quant; F4's row values; the size delta; that
the chat template also changed and what Step 3 found; and that §4's "**v1 explicitly excludes
speculative decoding**, so no `mtp-*.gguf` is downloaded" sentence is still true — the Qwen MTP head
is not an `mtp-*.gguf`, and the pin script's `mtp-` blocklist is unaffected.

- [x] **Step 6: Verify**

Run: `npm test && npm run build`
Expected: PASS. The catalog and pin-script tests will have needed their expectations updated in Step
1-2; nothing else should move.

- [x] **Step 7: Commit**

```bash
git add src/local-llm/ scripts/pin-local-models.mjs tests/ docs/superpowers/decisions/
git commit -m "feat(local-llm): ship the MTP-bundled Qwen3.5 GGUFs"
```

---

### Task 3: Carry the draft depth over the wire

Rust plumbing plus guest types. No engine behaviour yet — the field arrives and is ignored, and the
suite stays green. **`speculative_decoding` already exists (F10) and must not be redeclared.**

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/models.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts`
- Modify: `src/extensions-default/local-model-provider.ts`

**Interfaces:**
- Consumes: `speculative_decoding: Option<String>` (`models.rs:15`) — **already present**
- Produces: `LoadModelRequest.draft_max_tokens: Option<u32>` (absent ⇒ llama.cpp's `n_max` default of 3, F8); guest-js `loadModel({ draftMaxTokens, … })`

- [ ] **Step 1: Add the field**

In `models.rs`, beside `speculative_decoding` (`:15`) and `context_size`. Doc-comment it with the two
facts that make it load-bearing: it is llama.cpp's `common_params_speculative_draft::n_max`
(`common.h:303`, default 3), **and** it is the value `n_rs_seq` is derived from (F8) — so raising it
raises recurrent-snapshot RAM linearly (19.27 MiB per step on the 0.8B, 50.3 MiB on the 9B). It is
meaningless for `runtime: "litert-lm"` (whose MTP head is inside the `.litertlm` artifact and whose
depth is not ours to set) and must be `None` there.

- [ ] **Step 2: Send it from the provider**

`local-model-provider.ts:472` and `:517` already send `speculativeDecoding`. Add `draftMaxTokens`
next to it. **Leave it unset (omitted) for now** unless there is a reason to differ from llama.cpp's
default — an unset field that reads the upstream default is better than a duplicated constant that
can drift.

- [ ] **Step 3: Verify**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Then: `npm test && npm run build`
Expected: PASS all. Every `LoadModelRequest` construction site in the Rust tests
(`llama_cpp_engine.rs:506`, `:526`, `:592`, `:678`, `:706`, `:818`, `:903`, plus `engine.rs:314`)
needs the new field; a missing one is a compile error, which is the point.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/ src/extensions-default/local-model-provider.ts
git commit -m "feat(local-llm): carry the speculative draft depth on load_model"
```

---

### Task 4: Honour `speculative_decoding`, derive `n_rs_seq`, build the MTP context

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/mod.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama_cpp_engine.rs`

**Interfaces:**
- Consumes: Task 1's recorded ownership shape; Task 3's `draft_max_tokens`
- Produces:
  - `ContextParams { context_size, n_threads, n_rs_seq }` — `n_rs_seq` **derived**, defaulting to 0
  - `LlamaCppEngine::load` populating an `Option<Speculator>` in its slot
  - `supports_speculative_decoding: Some(bool)` on `LoadModelResponse`/`StatusResponse` for llama-cpp

- [ ] **Step 1: Write the failing tests**

Unconditional (no GGUF, no env var) where possible:

- `speculative_decoding: Some("off")` ⇒ no MTP context is built, `n_rs_seq` is 0, and
  `supports_speculative_decoding` reports the model's *capability*, not the mode.
- `speculative_decoding: Some("on")` against an artifact with no MTP head ⇒ an attributable error
  whose message reaches `MTP_UNSUPPORTED_MARKER`'s substring (`local-model-provider.ts:266` —
  `"does not support speculative decoding"`), **not** a silent downgrade. That marker string is a wire
  contract with the JS side; pin it in a test.
- `speculative_decoding: Some("auto")` against an artifact with no MTP head ⇒ plain decoding, no
  error, no warning.
- The derived `n_rs_seq` is `draft_max_tokens.unwrap_or(3)` when MTP is active **and** the target arch
  is Qwen3.5/Qwen3.5-MoE, and `0` in every other case (F8). Pin the whole table with one
  exact-comparison test — the predecessor branch used exactly this shape for
  `constrained_decoding_enabled_for` and it is the right one.
- **Release-before-load still holds with two contexts.** The predecessor's Critical OOM invariant
  (`load_releases_the_previous_model_before_attempting_the_new_one`, `llama_cpp_engine.rs:562`) must
  be extended: the MTP context and the `MtpSpeculative` are released too, and deleting either release
  path must turn the suite red **without** `PIDROID_GGUF_TEST_MODEL` set. Mutation-verify both.
- Env-gated, behind the real MTP GGUF: an MTP context is created and `effective_n_rs_seq()` reports
  the derived value un-clamped.

- [ ] **Step 2: Derive `n_rs_seq`**

Replace the `N_RS_SEQ` constant's *use site* (`context.rs:155`), not the constant's documentation —
that 80-line comment is the specification and stays, updated to point here and to F8's cost table.
`ContextParams` gains `n_rs_seq: u32`; `LlamaCppEngine::load` computes it as
`draft_max_tokens.unwrap_or(3)` when MTP is active and `0` otherwise, and llama.cpp clamps it to 0 for
every non-Qwen3.5 arch anyway (F8). Keep `effective_n_rs_seq()` (`context.rs:207`) as the
observability seam.

One behaviour the doc comment already flags and that now becomes live: any non-zero `n_rs_seq`
switches `init_batch` from `split_equal` to `split_seq`. With our single sequence the two agree, so it
costs nothing — but re-read that note before touching batching.

- [ ] **Step 3: Build the MTP context and own it**

Target context unchanged. MTP context via `new_context(backend, params.with_ctx_type(
LlamaContextType::Mtp))` over the **same `ModelRef`** — **not** `new_context_with_ctx_other` (F7).
Wrap both in `MtpSpeculative`, following **Task 1 Step 3's recorded ownership shape** — do not
re-derive it here.

Map `LlamaContextLoadError::NullReturn` from the MTP context to the "no MTP head" error using the
exact value Task 1 Step 2 recorded (F6). Do not add a separate GGUF-header sniff for
`nextn_predict_layers`: llama.cpp's own gate is authoritative and cannot drift from the loader.

Report `supports_speculative_decoding: Some(true)` when an MTP context was successfully built and
`Some(false)` otherwise, replacing the `None`s at `llama_cpp_engine.rs:332` and `:451` (and the
now-wrong comment above them). That field is already consumed by `local-model-provider.ts`; this makes
the llama-cpp arm honest.

- [ ] **Step 4: Verify**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Then re-run each Step 1 mutation by hand and confirm red.
Then: `bash scripts/check-llama-shim-symbols.sh` against a built artifact, extended per Task 7 if it
has not been yet.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/
git commit -m "feat(local-llm): build an MTP draft context and derive n_rs_seq from the draft depth"
```

---

### Task 5: Draft-and-verify in the decode loop

**This is where the correctness risk sits.** Everything before it is plumbing.

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/speculate.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/generate.rs`

**Interfaces:**
- Consumes: Task 4's resident `Speculator`
- Produces: `speculate::step(...) -> Result<StepOutcome>` — one draft-and-verify iteration returning the accepted tokens; `generate.rs`'s loop calling it when a speculator is resident and falling through to the existing single-token path when not

- [ ] **Step 1: Write the failing tests**

- **Output identity under greedy sampling.** Env-gated against the real MTP GGUF: the same prompt,
  decoded with and without MTP at temperature 0, must produce **identical token id sequences**. This
  is the single most important test in the plan. Task 1 Step 5 proved it is achievable outside the
  engine; this pins it inside the engine.
- Cancellation mid-draft settles promptly and leaves no in-flight job (the predecessor's "generate
  must return promptly" contract, documented on `LocalLlmEngine::generate`).
- Stop sequences are honoured **within** an accepted draft batch, not only at batch boundaries — a
  drafted batch that straddles a stop sequence must truncate at it. `stream_decode.rs`'s incremental
  UTF-8 + stop-sequence decoder is the right place to check; read its `n_rs_seq` note at `:27`, which
  Task 4 has just made live.
- Prefix reuse still behaves. `append_only_prefix_len` is append-only (version-choice §10.2) and
  therefore never asks for a rollback; MTP now does, through `accept()`. Assert the two do not
  interfere — specifically that a cancelled or partially-accepted turn leaves `cached_tokens`
  consistent with the KV cache, via `invalidate_cache()` where it cannot.
- A `MtpSpeculativeError` from any step degrades to plain decoding for the rest of the turn, with one
  `console.error`-grade log, rather than failing the turn.

- [ ] **Step 2: Implement the step**

`begin` once per turn; `process` after each target decode; `draft`; decode the drafted tokens as one
batch against the target; compare against what the target's own sampler would have chosen; accept the
matching prefix; `accept(n_accepted)`; roll the target's recurrent state back past the rejected tail
(this is what `n_rs_seq` pays for).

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
Constraints). If a batch of three accepted tokens cannot be expressed as three ordinary token events,
stop and escalate.

- [ ] **Step 4: Verify**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm` (with and without
`PIDROID_GGUF_TEST_MODEL` pointing at the MTP GGUF), then
`source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`.
Expected: PASS. The greedy-identity test must genuinely run — check it is not SKIPping.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/
git commit -m "feat(local-llm): draft-and-verify decoding on the llama.cpp engine"
```

---

### Task 6: Make the Settings control tell the truth for llama-cpp

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Modify: `src/extensions-default/local-model-provider.ts`
- Test: `tests/e2e/local-model-speculative-journey.spec.ts` (create) — **journey test, per AGENTS.md's layer-4 rule: this spans Settings→Chat and must survive an unmount/remount. Write the spec before implementing.**

**Interfaces:**
- Consumes: Task 4's `supports_speculative_decoding: Some(bool)` from the llama-cpp engine
- Produces: no new wire field; the existing control's copy, enablement and error path made correct for both runtimes

- [ ] **Step 1: Write the journey spec first**

`tests/e2e/local-model-speculative-journey.spec.ts`, against the mocked Tauri IPC:

- "Speculative decoding (MTP)" = **On** with a Qwen llama-cpp model selected ⇒ load succeeds and the
  status reports `supportsSpeculativeDecoding: true`.
- **On** with a **Gemma** llama-cpp model (no MTP head in the single artifact we ship — Path B is not
  done) ⇒ the existing unsupported-marker path (`local-model-provider.ts:266`, `:275`) fires with its
  existing copy, and the existing remedy text ("set … to Auto or Off in Settings → Local model") still
  matches what the UI offers.
- **Auto** on a model with no MTP head ⇒ plain decoding, no error, no warning.
- Setting the mode in Settings and then switching to Chat applies it to the *next* load — cross-tab,
  which is why this is a journey test.
- The mode survives a Settings unmount/remount (it is already persisted; this is the regression
  guard).

- [ ] **Step 2: Implement**

Minimal. The control, its persistence and its Pi RPC command all exist (F10). What changes is that
`supportsSpeculativeDecoding` is now sometimes `true` for a llama-cpp model.

Check the copy: `MTP_UNSUPPORTED_MESSAGE` (`local-model-provider.ts:275`) already says "**This
model** doesn't support MTP", which is per-entry and correct — the runtime-level framing that would
now be wrong is not there. Verify rather than assume, and leave it alone if it is already right.

- [ ] **Step 3: Verify**

Run: `npx playwright test tests/e2e/ && npm test && npm run build`
Expected: PASS. Re-run the existing local-model journey specs — this touches shared state.

- [ ] **Step 4: Commit**

```bash
git add src/ui/ src/extensions-default/ tests/e2e/
git commit -m "feat(local-llm): report speculative-decoding support per entry, not per runtime"
```

---

### Task 7: Verification and documentation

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

`tests/desktop/local-llm-mtp.spec.ts`, alongside `tests/desktop/local-llm-llama.spec.ts`'s four tests
(load / stream / cancel / LiteRT-LM rejection). This is the **only** layer that puts the real engine
behind real Tauri IPC without a device (F12).

Cover: load the shipping Qwen entry through `plugin:local-llm`'s real `load_model` with
`speculativeDecoding: "on"`; assert `supportsSpeculativeDecoding: true` comes back over the real IPC
hop; stream a generation and assert tokens arrive on the real `Channel`; cancel mid-draft; and assert
`speculativeDecoding: "on"` against an artifact with no MTP head rejects with the marker string.

**The fixture needs no change** — it already fetches the shipping entry's own GGUF, which Task 2 made
the MTP build (F12). Confirm the download is 549,698,976 B and `df -h` still has room.

- [ ] **Step 2: Extend the dangling-symbol guard**

`scripts/check-llama-shim-symbols.sh` asserts zero undefined and at least one defined `common_chat_*`
/ `pidroid_chat_*` symbol. Add the same two assertions for `llama_rs_mtp_speculative_*`. The trap is
identical (an unreferenced rlib silently dropped from a cdylib, failing only at `dlopen` on device)
and this is the only automated defence against it. The script already runs via the `post*` hooks on
`test:android:build` / `build:apk`.

- [ ] **Step 3: Android coverage**

Extend `tests/android/local-llm-llama.spec.ts` with `speculativeDecoding` in its `mod.loadModel(...)`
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

`docs/architecture/local-llm.md` gains an MTP section covering: that Qwen3.5's MTP head is **inside
the weights file** and Gemma 4's is a separate drafter we do not ship (F1/F3/F11); the
`nextn_predict_layers` discriminator and llama.cpp's own context-creation gate (F6); that the draft
context is over the same model and `ctx_other` is Gemma-only (F7); the derived `n_rs_seq`, why only
Qwen3.5 pays it, and the cost table (F8); and that the `speculative_decoding` control is one control
across both runtimes (F10).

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

# Path B — Gemma 4 companion drafter (OPTIONAL, skippable)

**Do not start this because Path A finished.** Start it only if someone has decided, explicitly, that
Gemma 4 needs MTP too. It is the expensive path, and here is exactly why:

| what it needs | Path A | Path B |
|---|---|---|
| catalog schema (`LocalModelArtifact`, `modelArtifacts`, per-slot drafter resolution) | — | **yes** |
| `orphan-sweep.ts` (a third known artifact filename, plus a new orphan rule) | — | **yes** |
| pin script (a second, inverse selector; two pinned files per entry) | — | **yes** |
| downloader / Settings (per-artifact progress, per-artifact `downloadId` persistence, "ready" only when all artifacts verify) | — | **yes** |
| wire (`drafter_path`) | — | **yes** |
| drafter/target pairing validation (`embedding_length_out`, the `file_type` trap) | — | **yes** |
| two `LlamaModel`s under one `MtpSpeculative<'model>` lifetime | — | **yes, UNVERIFIED** |
| `is_mem_shared == true` code path in `common/speculative.cpp` | — | **yes, untested by Path A** |
| `n_rs_seq` | derived, non-zero | always clamped to 0 (F8) — free |
| extra download | 0 (same file) | ~59 MB per entry |

Everything below is preserved from the first draft of this plan, re-checked, and left at the
granularity it had. It is a sketch, not a worked plan — if Path B is commissioned, it gets its own
spike first (the `is_mem_shared == true` path and the two-model lifetime question are both unproven).

### Task B1: Multi-artifact catalog entries

Pure TypeScript data layer.

- `export interface LocalModelArtifact { kind: "weights" | "drafter"; url: string | null; fileName: string | null; sizeBytes: number | null; sha256: string | null; }`
- `LocalModelEntry.drafter?: LocalModelArtifact | null` (and on `AuthoredModelEntry`, `LocalModelVariant`)
- `drafterFileName()` → `"drafter.gguf"`; `modelArtifacts(entry, soc)` → weights first, drafter second
- **`modelRelativePath(entry, soc)`'s signature and return value are unchanged** — it still means "the
  weights", and adding a drafter must not move them. Write that anti-regression test first.
- Drafter resolution is **per slot**, exactly as `runtimeForSlot` (`catalog.ts:669`) and
  `backendsForSlot` (`:687`) do: a variant's own drafter wins, a variant without one inherits. *This
  is the bug family the predecessor branch found five separate instances of.*
- A `runtime: "litert-lm"` entry with a drafter is a type error, or a `buildCatalog` throw with a
  pinned message.
- `orphan-sweep.ts`: `parseModelSlotPath` (`:32-41`) gains `drafter.gguf`; the runtime-mismatch check
  at `:86` gains the parallel drafter check (a `drafter.gguf` under an entry that declares none can
  never be selected again ⇒ orphan). Keep the existing short-circuit ordering that guards the
  `.find()!`.

### Task B2: Pin two files per entry

- `selectDrafterSibling(siblings)` beside `selectGgufSibling` (`pin-local-models.mjs:322`): a
  **positive, root-only match on the `mtp-` prefix** — the exact inverse of the weights selector's
  blocklist, and deliberately so. Keep both.
- `selectGgufSibling(siblings, "UD-Q4_K_XL")` must still return the **weights** from a fixture whose
  sibling list is the real `unsloth/gemma-4-E2B-it-qat-GGUF` listing. `NON_WEIGHT_GGUF_PREFIX_RE`
  (`:280`) must stay live: **deleting it must turn the test red**, and the assertion must be on the
  selected filename, not on an error string. (The predecessor branch shipped a *vacuous* mutation test
  here once — its triage row 13 — because the fallback error string happened to contain the asserted
  substring. Do not repeat that shape.)
- `selectDrafterSibling` returns exactly `mtp-gemma-4-E2B-it.gguf` — the **repo-root** alias, selected
  by *path*, not by size. On any Qwen fixture it returns `null`, not a throw.
- Two root-level `mtp-*.gguf` files ⇒ throw with a distinctive message; assert on **that** message.
- `CATALOG_REPOS` rows stay structurally alone — the drafter comes from the same repo and revision as
  the weights. A drafter from a different revision is a pairing hazard.
- Expect exactly two entries to gain a `drafter` object, with sizes 59,235,648 and 59,678,016 (F11),
  and **no** existing weights field to change.

### Task B3: Download and show two artifacts

**Journey test first** (`tests/e2e/local-model-speculative-journey.spec.ts`, extended):

1. A Gemma llama-cpp entry shows a single combined download, sized as weights + drafter.
2. Mid-download unmount/remount restores progress for **both** artifacts — the persisted
   `entry.id -> downloadId` map (`LocalModelSection.tsx:387`) is per-slot today and must become
   per-artifact, or the second download is orphaned on remount. This is the "persistence cycle gap"
   bug shape from `docs/dev/test-infrastructure.md`.
3. Weights complete + drafter still running ⇒ slot **not** ready, model not selectable.
4. Both complete ⇒ ready.
5. A drafterless entry (any Qwen row) is unchanged in every respect.

Implementation: generalise the per-slot download state (`LocalModelSection.tsx:129-151`, `:640-770`,
`:840-906`) from one `downloadId`/`absolutePath` to a map keyed by artifact kind. Progress is the
**sum** of bytes against the sum of `sizeBytes`; ready only when all artifacts verify. Keep the
placeholder-`downloadId` handling (`:148-151`) — it is subtle and correct. Extend
`orphan-sweep.ts`'s `isKnownCatalogSlot` rule, do not fork it.

### Task B4: Load the drafter, pair it, and speculate

- `LoadModelRequest.drafter_path: Option<String>`, sent via `modelArtifacts(entry, preferred.soc)` —
  **not** by string-appending to `modelRelativePath`.
- `llama/drafter.rs`: load via the existing `Model::load`, then validate the pairing per F11 —
  `general.architecture == "gemma4-assistant"` and `embedding_length_out == target's
  embedding_length`, failing loudly with both numbers on a mismatch. **Do not read
  `general.file_type`.** If the metadata is not reachable through `llama-cpp-2`'s model API, read it
  with the same GGUF header parse `llama/model.rs` already does, and say so in a comment rather than
  skipping the check.
- Drafter context via `new_context_with_ctx_other(&backend, params.with_ctx_type(Mtp), &target_ctx)`
  — **required here**, unlike Path A: `llama-context.cpp:91-97` throws
  `"Gemma4Assistant requires ctx_other to be set (this is normal during memory fitting)"` without it.
  Confirm during the spike whether that throw escapes to the caller or is swallowed by llama.cpp's own
  memory-fitting pass.
- **The unproven part.** `MtpSpeculative<'model>` takes two contexts with one lifetime parameter, and
  here they borrow two different `LlamaModel`s. `LlamaContext<'a>`'s only lifetime-bearing field is
  `pub model: &'a LlamaModel` (`llama-cpp-2-0.1.153/src/context.rs:26-34`), which reads as covariant, so the two *should*
  unify at the shorter lifetime — **reasoned from the type definition, never compiled. UNVERIFIED.**
  If it does not, the fix is structural (own both models in one struct, or a raw-pointer transmute as
  `llama_cpp_engine.rs` already does for `LlamaModel.model`).
- `n_rs_seq` stays 0 here — Gemma is clamped (F8).
- Drafters are never shared, cached across entries, or reused. A mismatched pair fails at load.

---

## What this plan does not claim

- **No speedup, of any size, anywhere.** Nothing has been measured. A low acceptance rate makes
  speculative decoding a net loss, and phone-class CPUs are exactly where that is most likely. Task 1
  Step 5 records an acceptance rate; that is not a speedup and must not be reported as one.
- **That the MTP-bundled Qwen GGUFs load at all.** Their headers were parsed and every field the
  `qwen35` loader reads is present and consistent (F3, F6). Neither file has been handed to llama.cpp.
  **UNVERIFIED**, and it is Task 1 Step 2.
- **That `MtpSpeculative` can be owned inside the engine's `self_cell`.** Reasoned from the type
  definitions; not compiled. **UNVERIFIED**, and it is Task 1 Step 3.
- **That `llama_rs_mtp_speculative_*` survives the Android cdylib link.** The identical trap for
  `common_chat_*` cost this project a device-only `dlopen` failure. **UNVERIFIED**, and it is Task 1
  Step 6 plus Task 7 Step 2.
- **That tool calling and thinking still work on the MTP artifact.** The flags were set against the
  non-MTP build and the embedded chat template is a different, newer file (F5). **UNVERIFIED**, and it
  is Task 2 Step 3. Note the template change is a publisher-revision skew, not an MTP effect — which
  makes it uncontrolled, not benign.
- **What the extra tensors cost in resident RAM when MTP is off.** The on-disk delta is measured:
  **+16.4 MiB (0.8B) / +179.6 MiB (9B)**, +3.2% / +3.3% (F4). The MTP block's tensors are created
  unconditionally by the loader (`qwen35.cpp:123-126`), so they are part of the model either way — but
  the engine leaves `use_mmap` at llama.cpp's default (`llama/model.rs:126` — `use_mmap: None`), so
  pages that are never touched need not be resident. **The resident-RAM delta has not been measured.**
  Do not quote the disk delta as a RAM delta, and do not speculate about decode speed with MTP off.
- **That the Gemma 4 QAT weights or their drafter load at all.** Neither Gemma GGUF has ever been
  loaded in this project. **UNVERIFIED**, and it is Path B's problem.
- **That the E4B root drafter alias is byte-identical to its `MTP/…-Q4_0.gguf`.** Confirmed by LFS oid
  for E2B; the E4B oid was not re-checked. **UNVERIFIED** (size matches).
- **That a Path A GO says anything about Path B.** Different `is_mem_shared` branch, different
  architecture, different lifetime question (F7).
- **Anything at all about on-device behaviour.** No emulator, no KVM, no phone.
