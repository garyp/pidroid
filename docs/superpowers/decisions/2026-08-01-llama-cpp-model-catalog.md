# GGUF model catalog for the llama.cpp runtime — locked

Date: 2026-08-01 · Branch: `claude/local-llm-llama-cpp` · Task 1 of the llama.cpp on-device runtime plan
(`.superpowers/sdd/2026-07-31-local-llm-llama-cpp/`).

This document **locks** the exact GGUF artifacts PiDroid will ship for the llama.cpp (`runtime:
"llama-cpp"`) entries, and the small model the Android emulator suite uses. No code lands here — the
`runtime` field these entries need does not exist until Task 2, and Task 8 pins the network-derived
values into `catalog-data.json`. This is the decision; the code follows.

Everything below was verified **first-hand from this machine** against huggingface.co and against the
two candidate `llama-cpp-sys-2` vendorings, extracted locally from crates.io. Nothing is carried over
from the spec, whose model section is explicitly marked unverified. Every URL opened is listed in
§9.

---

## 1. What is locked

Four shipping models, matching the LiteRT-LM catalog's coverage (`qwen3-0.6b`, `qwen3-8b`,
`gemma-4-e2b-it`, `gemma-4-e4b-it`), plus one emulator-test model.

| catalog `id` | model | quant | file size | HF publisher |
|---|---|---|---|---|
| `qwen3.5-0.8b` | Qwen3.5 0.8B (instruct) | Q4_K_M | 532,517,120 B (0.50 GiB) | unsloth |
| `qwen3.5-9b` | Qwen3.5 9B (instruct) | Q4_K_M | 5,680,522,464 B (5.29 GiB) | unsloth |
| `gemma-4-e2b-it` | Gemma 4 E2B instruction-tuned | Q4_K_M | 3,106,738,272 B (2.89 GiB) | unsloth |
| `gemma-4-e4b-it` | Gemma 4 E4B instruction-tuned | Q4_K_M | 4,977,171,584 B (4.63 GiB) | unsloth |
| `smollm2-135m-instruct` | SmolLM2 135M Instruct (test-only) | Q8_0 | 144,811,072 B (0.13 GiB) | unsloth |

Full per-entry field values in §6, ready-to-run download table in §10.

**Why Qwen3.5 and not Qwen3.6:** see §3 — Qwen3.6 *would* load (it reuses the `qwen35`
architecture), but Qwen ships no 3.6 model below 27B, so there is no phone-sized 3.6 to pick.

**Why plain Q4_K_M and not the QAT export for Gemma 4:** see §5 — the QAT GGUF is real, is good, and
is *smaller*, but its dominant block type is Q4_0 and the plan's hard constraint is "Q4_K_M is the
quality floor". Q4_K_M is locked; the QAT files are recorded as a documented, ready-to-swap A/B
alternate with their own (tier-2, optional) download rows.

---

## 2. Input to the version decision (Task 4)

> **Read this before choosing the `llama-cpp-sys-2` version.** Task 4 picks between the pinned
> fallback `=0.1.146` and a newer release. This task checked both, because Task 4 had not run yet.

Candidates checked, by downloading each `.crate` from crates.io and reading the vendored
`llama.cpp/src/llama-arch.cpp` directly:

| crate version | published | vendored llama.cpp submodule | that commit's date |
|---|---|---|---|
| `llama-cpp-sys-2` **0.1.146** (pinned fallback) | 2026-04-30 | `e21cdc11a0461d8b0cbd28cc356d993bf6be7282` | 2026-04-13 |
| `llama-cpp-sys-2` **0.1.153** (current release as of today) | 2026-07-28 | `9e3b928fd8c9d14dbf15a8768b9fdd7e5c721d66` | 2026-06-07 |

`0.1.153` is `max_version`/`newest_version`/`default_version` on crates.io today.

### Architecture support — the headline

**Both vendorings carry every architecture we need. No model in this document is gated on the newer
crate.**

| architecture we need | in 0.1.146 | in 0.1.153 |
|---|---|---|
| `qwen35` (`LLM_ARCH_QWEN35`) — Qwen3.5 **and** Qwen3.6 | ✅ `llama-arch.cpp:42` | ✅ `llama-arch.cpp:42` |
| `gemma4` (`LLM_ARCH_GEMMA4`) — Gemma 4 E2B/E4B | ✅ `llama-arch.cpp:59` | ✅ `llama-arch.cpp:59` |
| `llama` — SmolLM2 | ✅ | ✅ |

There is **no** `qwen36` / `qwen3.6` string anywhere in either vendoring's `llama-arch.h`,
`llama-arch.cpp` or converter — and there does not need to be (§3).

Both vendorings also have the Gemma-4-specific tool-call parser the spec credits
(`common_chat_params_init_gemma4` / `COMMON_CHAT_FORMAT_PEG_GEMMA4` — 6 hits in `common/chat.cpp` in
each).

**On the `test-chat.cpp` fixtures — attribution matters here.** Neither `.crate` vendors a `tests/`
or a `models/` directory at all; each ships only `cmake/ CMakeLists.txt common/ convert_hf_to_gguf.py
ggml/ include/ pocs/ src/ tools/ vendor/`. The fixture claim is therefore about **upstream llama.cpp
at each vendored submodule commit**, which is what I actually read (the two `raw.githubusercontent.com`
URLs in §9): both `e21cdc11` and `9e3b928f` carry `models/templates/Qwen3.5-4B.jinja` and
`models/templates/google-gemma-4-31B-it.jinja` and exercise them in `tests/test-chat.cpp`, including
through the PEG tool-call tester. So both of our families are upstream-regression-tested for tool
calling at both commits — but that testing lives in upstream's repo, not in the crate we compile.

### Where the two versions *do* differ, and why it still matters

Architecture presence is not the whole story. Three concrete deltas, all found by diffing the
extracted crates:

1. **`Qwen3.5 is a hybrid (recurrent) architecture.** `llm_arch_is_hybrid()` returns `true` for
   `LLM_ARCH_QWEN35`/`QWEN35MOE` in **both** versions — Qwen3.5 interleaves gated-delta-net linear
   attention with full attention (`full_attention_interval = 4`, so 1 in 4 layers is full attention).
   This is not a Qwen3-style plain transformer, and it changes how context reuse behaves.

2. **Recurrent-state rollback exists only in 0.1.153.** `llm_arch_supports_rs_rollback()` and the
   `llama_context_params::n_rs_seq` knob ("number of recurrent-state snapshots per seq for rollback",
   `include/llama.h:341`, marked EXPERIMENTAL) are **new in 0.1.153** and return `true` for exactly
   `QWEN35`/`QWEN35MOE`. The string `n_rs_seq` appears **0 times** anywhere in 0.1.146's vendored
   tree. On 0.1.146 there is no way to snapshot/rewind the recurrent half of a Qwen3.5 context, so any
   context edit that is not a pure append forces a full reprocess of the prompt. If the llama.cpp
   provider wants prefix reuse across turns for Qwen3.5 — the direct analogue of the prefix-delta rule
   in `docs/architecture/local-llm.md` — **0.1.153 is required.**

3. **`qwen35.cpp` was reorganized and extended.** 0.1.153 moves hparam loading into a
   `llama_model_qwen35::load_arch_hparams` class method and adds NextN/MTP layer handling
   (`LLM_KV_NEXTN_PREDICT_LAYERS`, explicit `LLM_KV_ATTENTION_RECURRENT_LAYERS` array support) —
   401 diff lines. 0.1.146 has the equivalent logic inline in `llama-model.cpp`'s big switch
   (`case LLM_ARCH_QWEN35:` around line 2776) with the *same* size mapping
   (`n_layer==24 && n_embd==1024 → LLM_TYPE_0_8B`, `n_layer==32 → LLM_TYPE_9B`) — i.e. our exact two
   Qwen models are named correctly in both. 0.1.153 additionally splits `gemma4-iswa.cpp` into
   `gemma4.cpp` + `gemma4-assistant.cpp` and adds `LLM_ARCH_GEMMA4_ASSISTANT` (for
   `google/gemma-4-*-it-assistant`, which we do **not** ship).

**Recommendation to Task 4: prefer 0.1.153.** It is not required for *loading* any locked model, so
if the build spike's `=0.1.146` pin turns out to be load-bearing for the Android toolchain, nothing in
this catalog breaks. But 0.1.153 is the version that makes Qwen3.5 context reuse possible at all, and
the build spike (`docs/superpowers/decisions/2026-07-31-llama-cpp-android-build-spike.md`) already
flags that `llama-cpp-2 = "=0.1.144"` does not pin `llama-cpp-sys-2` and the mismatch is a hard
compile error — so the version pair has to be chosen deliberately either way.

---

## 3. Qwen: which family, and why 3.6 is out on size, not on architecture

The brief said to prefer Qwen3.5 **or** Qwen3.6 and to confirm 3.6's architecture before choosing it.
The answer is more interesting than "absent":

**Qwen3.6 does not have its own architecture.** `https://huggingface.co/Qwen/Qwen3.6-27B/resolve/main/config.json`
reports:

```
architectures: ["Qwen3_5ForConditionalGeneration"]
model_type: "qwen3_5"        text_config.model_type: "qwen3_5_text"
```

— byte-identical family markers to `Qwen/Qwen3.5-0.8B` and `Qwen/Qwen3.5-9B`. Qwen3.6 is a retrain on
the Qwen3.5 architecture, so it converts to GGUF `general.architecture = qwen35` and loads on **both**
vendorings. Community GGUFs exist (`unsloth/Qwen3.6-27B-GGUF`, `bartowski/Qwen_Qwen3.6-35B-A3B-GGUF`),
consistent with that.

**It is out anyway, on size.** Every Qwen3.6 release is 27B-dense or 35B-A3B-MoE or larger — there is
no 3.6 at anything near 0.6B or 8B. `Qwen3.6-27B` at Q4_K_M is ~16 GB; that is not a phone model, and
it is nowhere near parity with the `qwen3-0.6b`/`qwen3-8b` entries we are replacing. So:

- small slot → **Qwen3.5-0.8B** (nearest release to 0.6B; Qwen3.5's ladder is 0.8B / 2B / 4B / 9B / 27B / 35B-A3B / 122B-A10B / 397B-A17B)
- larger slot → **Qwen3.5-9B** (nearest release to 8B)

This is a **correction to the spec**, which framed 3.6 as needing an architecture check. The
architecture check passes; the size check is what rules 3.6 out.

### Verified from the GGUF files themselves

Read by HTTP-range-parsing each file's GGUF header directly (magic/version/KV section), not from a
model card:

| | `Qwen3.5-0.8B-Q4_K_M.gguf` | `Qwen3.5-9B-Q4_K_M.gguf` |
|---|---|---|
| `general.architecture` | `qwen35` | `qwen35` |
| `general.size_label` | `0.8B` | `9B` |
| `general.file_type` | 15 (= `MOSTLY_Q4_K_M`) | 15 (= `MOSTLY_Q4_K_M`) |
| `qwen35.context_length` | 262144 | 262144 |
| `qwen35.block_count` | 24 | 32 |
| `qwen35.embedding_length` | 1024 | 4096 |
| `qwen35.attention.head_count` / `_kv` | 8 / 2 | 16 / 4 |
| tensor count | 320 | 427 |
| `tokenizer.ggml.model` | `gpt2` | `gpt2` |
| embedded `tokenizer.chat_template` | 7,816 chars | 7,816 chars |
| — `tools` / `tool_call` occurrences | 6 / 22 | 6 / 22 |
| — `enable_thinking` occurrences | 2 | 2 |
| — `<think>` occurrences | 4 | 4 |
| single file (no `-0000N-of-0000M`) | ✅ | ✅ |

All template occurrence counts in this document are **case-sensitive** substring counts against the
GGUF-embedded `tokenizer.chat_template`.

Tool calling: **yes**, `<tool_call>`-delimited JSON, template-embedded, and the family has a
`tests/test-chat.cpp` PEG fixture in upstream llama.cpp at both candidate commits. Thinking: **yes**,
gated on `enable_thinking`, delimited with `<think>`/`</think>` — which
`src/agent/local-llm/response-text-scanner.ts` already knows, so no scanner change is needed for the
Qwen entries.

Both repos also contain `mmproj-*.gguf` (Qwen3.5 is natively multimodal) — at the pinned revisions,
`mmproj-{BF16,F16,F32}.gguf`. Those are **vision projectors, not shards** — v1 is text-only, so we
take only the single `-Q4_K_M.gguf` and skip them. Neither Qwen repo contains any `mtp-*.gguf`; the
Gemma repos do, and that is handled in §4.

### Amendment, 2026-08-03: both Qwen rows swapped to the MTP-bundled builds — user-directed

The two Qwen catalog entries (`qwen3.5-0.8b`, `qwen3.5-9b`) now ship
`unsloth/Qwen3.5-{0.8B,9B}-MTP-GGUF` instead of `unsloth/Qwen3.5-{0.8B,9B}-GGUF`. **Same weights, same
publisher, same `Q4_K_M` quant, same single file, same `general.architecture = qwen35`.** This
annotates rather than retracts everything above — the family/size reasoning that picked 0.8B and 9B is
untouched, and so is every §3 conclusion about tool calling and thinking.

**Why now, when MTP is not implemented.** The user directed it, and the rationale is pre-caching: the
MTP head ships *inside* the same GGUF (Qwen3.5's converter bundles it by default — see
`docs/superpowers/plans/2026-08-02-local-llm-mtp-speculative-decoding.md` F1/F3), so a device that
downloads the model today already holds the artifact speculative decoding will need, and pays no
second multi-gigabyte download when it lands. Until then the model is used exactly as before, with the
head present and unused. **This is not a claim that MTP works** — nothing in the engine reads
`speculative_decoding` on the llama.cpp path yet.

**The pinned values** (re-resolved live against the HF API on 2026-08-03, and the 0.8B additionally
`sha256sum`-verified on the downloaded bytes — both matched the plan's F4 table verbatim):

| catalog id | repo | revision SHA | filename | size (bytes) | sha256 |
|---|---|---|---|---|---|
| `qwen3.5-0.8b` | `unsloth/Qwen3.5-0.8B-MTP-GGUF` | `cf8a611f6ed2c2060046219a19f12cd3d5ecd67c` | `Qwen3.5-0.8B-Q4_K_M.gguf` | 549698976 | `ac7c9d7a1b3e3695bb3bd50f8ceaa97f9c93e99ccc3d3d1a620301b6dd6d3d86` |
| `qwen3.5-9b` | `unsloth/Qwen3.5-9B-MTP-GGUF` | `9716a636ee4bddc3fed678220b7a33dd2a4160ae` | `Qwen3.5-9B-Q4_K_M.gguf` | 5868826976 | `e8dd94817e95d6c0939102049d068418269978377b13616c4726235e232841fe` |

**The size cost, against the rows this replaces:**

| entry | was | now | delta |
|---|---|---|---|
| `qwen3.5-0.8b` | 532,517,120 B | 549,698,976 B | **+17,181,856 B (+16.4 MiB, +3.23%)** |
| `qwen3.5-9b` | 5,680,522,464 B | 5,868,826,976 B | **+188,304,512 B (+179.6 MiB, +3.31%)** |

**The resident cost of the unused head — measured, not inferred.** Two loads of
`LlamaCppEngine::load` at an identical `n_ctx = 4096`, reading llama.cpp's own loader log:

| | non-MTP | MTP | delta |
|---|---|---|---|
| tensors | 320 | 335 | +15 |
| `n_layer` / `n_layer_all` | 24 / 24 | 24 / **25** | trunk unchanged |
| model params | 752.39 M | 772.85 M | +20.46 M |
| `CPU_Mapped model buffer size` | 497.39 MiB | 513.78 MiB | **+16.39 MiB** |
| `CPU_REPACK model buffer size` | 160.88 MiB | 196.03 MiB | **+35.15 MiB** |
| `CPU KV buffer size` | 48.00 MiB | 48.00 MiB | **0** |
| `CPU RS buffer size` | 19.27 MiB | 19.27 MiB | **0** |

So: **the MTP weights are resident, not skipped.** `llama.cpp/src/models/qwen35.cpp:123-126` runs
`load_block_mtp` unconditionally over `[n_layer, n_layer_all)` with `flags = 0` (required) — there is
no "only when an MTP context exists" gate on the tensor side, and the log shows
`create_tensor: loading tensor blk.24.nextn.{eh_proj,enorm,hnorm,shared_head_norm}.weight` on a plain
load. The mapped delta tracks the file delta; the `CPU_REPACK` delta is larger (+35.15 MiB) because
ggml repacks the MTP block's quantized attention/FFN weights into the CPU-optimized layout like any
other block. Call it **~52 MiB of extra resident footprint on the 0.8B**, of which ~35 MiB is real heap
rather than reclaimable page cache.

**No extra KV is allocated**, and that is by design: `llama-model.cpp:2070-2076` filters the Qwen3.5
hybrid cache to `il < hparams.n_layer()` for both the attention and recurrent halves, so block 24 is
excluded from a non-MTP context's memory entirely. The `il >= hparams.n_layer()` filter at `:2136-2138`
only applies when `ctx_type == LLAMA_CONTEXT_TYPE_MTP`, which nothing constructs today. The `mtp_only`
branch at `qwen35.cpp:40` is likewise not taken: it fires only for the *split* MTP-only GGUF (nextn
present **and** `blk.0.attn_norm.weight` absent), and our bundled file has the trunk.

**The chat template changed too, and that is the part worth reading.** The MTP repos were last
modified 2026-05-16 where the non-MTP ones have not moved since 2026-03-02, so a newer publisher
template rides along with the head. **This is revision skew, not an MTP effect.** Parsed out of both
local GGUF headers:

| | non-MTP | MTP |
|---|---|---|
| `tokenizer.chat_template` length | 7,816 chars | **7,991 chars** |
| `<tool_call>` / `</tool_call>` | 5 / 3 | 5 / 3 |
| `tools` / `enable_thinking` | 6 / 2 | 6 / 2 |
| `<think>` / `</think>` | 4 / 5 | 4 / 5 |
| `raise_exception` | 8 | **5** |

Every family the tool-call and thinking machinery keys on is unchanged; what the new template drops is
three `raise_exception` guards ("No user query found in messages.", "System message must be at the
beginning.", "Unexpected message role."), replacing them with merge/skip behaviour for up to two
leading `system`/`developer` messages.

**Those three guards are inert for PiDroid's prompt assembly**, checked rather than assumed:
`llama/generate.rs`'s `to_chat_messages` emits **at most one** leading `system` message (from the
separate `system_prompt` request field, `:184-190`) and maps every wire message to exactly
`assistant` / `tool` / `user` — an unknown role is passed through as `user`, never as a second
`system`. We cannot produce the shapes the removed guards used to catch, so the new template renders
identically for every prompt we can build.

**`toolCalling: true` and `thinking: true` were re-verified on the new artifact, and both hold.**
`cargo test -p tauri-plugin-local-llm` with `PIDROID_GGUF_TEST_MODEL_TOOLS` pointed at the downloaded
0.8B MTP build: **61 passed, 0 failed, 0 skipped**, including
`a_tool_tuned_model_emits_a_structured_tool_call` (a structured `ToolCall` event, no tool syntax leaked
into answer text, and llama.cpp's own `Grammar triggered on regex: '<tool_call>'` proving the lazy
grammar actually armed) and `a_thinking_model_routes_reasoning_to_thinking_deltas`
(`thinking on: thinking=611 chars, answer=0 chars` / `thinking off: thinking=0 chars, answer=6 chars`).
`append_only_reuse_declines_a_qwen35_second_turn` still characterizes correctly at `keep=0`,
`n_rs_seq=0`. **No flag was changed.**

**Verified on the 0.8B only.** The 9B (5.9 GiB) did not fit in the verification sandbox's ~8.3 GiB of
free disk alongside the cargo target dir, so its flags carry by same-publisher / same-conversion
inference — same `nextn_predict_layers = 1`, same +15 tensors, templates differing only in the 9B's
one extra character. Stated as inference, not measurement.

**§4's "v1 explicitly excludes speculative decoding, so no `mtp-*.gguf` is downloaded" is still true
and still correctly worded.** The Qwen MTP head is *not* an `mtp-*.gguf` — these repos contain none
(re-checked at the pinned revisions), the head is inside the weights file. `selectGgufSibling`'s
`mtp-`/`mmproj-` blocklist is unaffected and the pin script needed **no logic change**, only the two
`hfRepo` strings — confirmed by running it live.

**One consequence the swap does NOT deliver, and it partly undercuts the pre-caching rationale.** A
device that already downloaded the non-MTP build will **silently keep using it**. The on-disk path
(`models/<id>/<soc>/model.gguf`) does not depend on the repo, so nothing about the slot changes;
`LocalModelSection.tsx`'s boot path (`resolveCompletedState`) re-verifies against
`onDiskRecord.downloadedSha256` — *the hash the file was verified against last time* — not against the
catalog's current `sha256`, finds the persisted verified flag, and reports the entry `ready`. The one
function that would catch the drift, `needsRedownload` in `ui/local-model-download-selection.ts`, is
called **only** from `handlePreferHardwareToggle`, never on boot. The orphan sweep is keyed on
`(id, soc)` slot validity and artifact *filename*, never on hash, so it does not fire either, and
neither the plugin nor the engine hashes the file at load. Net: existing installs keep the old
artifact until the user manually deletes and re-downloads; only fresh installs get the MTP build. Not
changed here — flagged so it is a known gap rather than a surprise when MTP lands.

---

## 4. Gemma 4 E2B / E4B

Verified the same way, from the GGUF headers:

| | `gemma-4-E2B-it-Q4_K_M.gguf` | `gemma-4-E4B-it-Q4_K_M.gguf` |
|---|---|---|
| `general.architecture` | `gemma4` | `gemma4` |
| `general.name` | `Gemma-4-E2B-It` | `Gemma-4-E4B-It` |
| **`general.size_label`** | **`4.6B`** | **`7.5B`** |
| `general.file_type` | 15 (= `MOSTLY_Q4_K_M`) | 15 (= `MOSTLY_Q4_K_M`) |
| `gemma4.context_length` | 131072 | 131072 |
| `gemma4.block_count` | 35 | 42 |
| `gemma4.embedding_length` | 1536 | 2560 |
| `gemma4.embedding_length_per_layer_input` | 256 | 256 |
| `gemma4.attention.head_count` / `_kv` | 8 / 1 | 8 / 2 |
| tensor count | 601 | 720 |
| `tokenizer.ggml.model` | `gemma4` | `gemma4` |
| embedded `tokenizer.chat_template` | 18,808 chars | 18,808 chars |
| — `tools` / `tool_call` occurrences | 3 / 15 | 3 / 15 |
| — `enable_thinking` occurrences | 5 | 5 |
| — `channel` occurrences | 7 | 7 |
| — `<think>` occurrences | **0** | **0** |
| single file | ✅ | ✅ |

### Sizing check — the PLE trap, confirmed and corrected

The spec says "E2B is 2.3B effective of **5B** total". The GGUF's own metadata says
`general.size_label = 4.6B` for E2B and `7.5B` for E4B, and the file carries
`gemma4.embedding_length_per_layer_input = 256` — the Per-Layer Embedding tables are in there.
**Budget against 4.6B / 7.5B total parameters, and against the real file sizes: 2.89 GiB and
4.63 GiB.** "E2B" as a RAM budget is off by a factor of ~2.

Corroborating: `https://huggingface.co/google/gemma-4-E2B-it/resolve/main/config.json` reports
`text_config` `num_hidden_layers: 35`, `hidden_size: 1536`, `vocab_size: 262144`, `sliding_window: 512`,
`num_kv_shared_layers: 20`. E4B: 42 layers, hidden 2560, `num_kv_shared_layers: 18`. The small sliding
window plus 20-of-35 KV-shared layers make Gemma 4's *KV cache* cheap; it is the *weights* that are
expensive.

### Thinking delimiters — the existing catalog caveat is now confirmed

`src/local-llm/catalog.ts`'s Gemma entries carry an "unverified on device" caveat that Gemma 4 may
delimit thinking with `<|channel>thought … <channel|>` rather than `<think>`. **Confirmed, first-hand,
from the template.** `https://huggingface.co/google/gemma-4-E2B-it/resolve/main/chat_template.jinja`
contains the tokens `<|channel>`, `<channel|>`, `<|think|>`, `<|tool_call>`, `<|tool_response>`,
`<|turn>`, `<turn|>` — and **zero** `<think>` tags. The GGUF-embedded template agrees (7 `channel`
hits, 0 `<think>` hits).

**Action for Task 8/9:** `src/agent/local-llm/response-text-scanner.ts` only knows the
`<think>`/`<thinking>` families. Gemma 4's thinking will render as ordinary answer text until
`<|channel>` / `<channel|>` are added to `THINKING_OPEN_MARKERS`/`THINKING_CLOSE_MARKERS`. This is not
a llama.cpp-specific bug — it affects the existing LiteRT-LM Gemma entries identically — but the
llama.cpp entries make it reproducible on a desktop, so it is cheap to fix now.

Tool calling: **yes** — and better supported than "inferred", because llama.cpp has a *specialized*
Gemma 4 parser (`COMMON_CHAT_FORMAT_PEG_GEMMA4`) in both vendorings, exercised against
`models/templates/google-gemma-4-31B-it.jinja` in upstream's `tests/test-chat.cpp` (the E-series
shares the Gemma 4 family template). Fixture coverage grew between the two commits: the
gemma-4 template is referenced at **1** call site in `e21cdc11` (0.1.146) and **3** in `9e3b928f`
(0.1.153); `Qwen3.5-4B.jinja` at **1** and **2** respectively. Both are covered at both commits;
0.1.153's coverage is simply broader.

### The other sibling-`.gguf` trap: `mtp-*.gguf` is a speculative-decoding drafter

The brief named two files that look like weights and are not. `mmproj-*.gguf` is covered in §3; the
**second is `mtp-*.gguf`, a Multi-Token-Prediction drafter for speculative decoding**, and unlike the
Qwen repos, **every Gemma 4 repo in this document ships one.** Verified at the pinned revisions:

| repo @ revision | drafter files present |
|---|---|
| `unsloth/gemma-4-E2B-it-GGUF@0314792d` | `mtp-gemma-4-E2B-it.gguf` (97,817,664 B) + `MTP/mtp-gemma-4-E2B-it-{BF16,F16,Q8_0}.gguf` |
| `unsloth/gemma-4-E4B-it-GGUF@bfc15c38` | `mtp-gemma-4-E4B-it.gguf` (98,653,248 B) + `MTP/mtp-gemma-4-E4B-it-{BF16,F16,Q8_0}.gguf` |
| `unsloth/gemma-4-E2B-it-qat-GGUF@66a399f6` (tier 2) | `mtp-gemma-4-E2B-it.gguf` (59,235,648 B) + `MTP/…-{BF16,F16,Q4_0,Q8_0}.gguf` |
| `unsloth/gemma-4-E4B-it-qat-GGUF@8c5a9e4f` (tier 2) | `mtp-gemma-4-E4B-it.gguf` (59,678,016 B) + `MTP/…-{BF16,F16,Q4_0,Q8_0}.gguf` |

(The repo-root `mtp-*.gguf` is byte-identical to the `MTP/` Q8_0 variant in the non-QAT repos and to
the `MTP/` Q4_0 variant in the QAT repos — same `lfs.oid` — i.e. it is a convenience alias, not a
fifth artifact.)

**These are neither shards nor weights.** A drafter is a small companion model used only to propose
tokens that the main model then verifies. **v1 explicitly excludes speculative decoding**, so no
`mtp-*.gguf` is downloaded, pinned, or shipped, and none appears in §10. The Qwen3.5 and SmolLM2
repos contain none at all.

**Action for Task 8 — this is the concrete failure mode.** The pin script's sibling-selection logic
(`selectGgufSibling` or equivalent) must **match positively on the quant tier** — i.e. select the file
whose name contains the target quant (`Q4_K_M`, `Q8_0`) — and must not fall back to "the `.gguf` in
this repo" or "the largest/first `.gguf`". Two independent reasons: an `mtp-*.gguf` sits in the repo
root next to the weights in four of the seven repos here, and the `MTP/` subdirectory contains a
`Q8_0` drafter that a naive quant-substring match on a **recursive** listing would happily select for
the SmolLM2-shaped `Q8_0` case. Constrain the search to the repo root **and** match the quant, or
blocklist the `mtp-`/`mmproj-` prefixes explicitly — preferably both.

---

## 5. The Gemma 4 QAT question (brief Step 3) — it exists, and it is *not* what we ship

`google/gemma-4-E2B-it-qat-q4_0-gguf` and `google/gemma-4-E4B-it-qat-q4_0-gguf` **both exist**, both
public/ungated. Verified:

- `gemma-4-E2B_q4_0-it.gguf` — 3,349,516,256 B, `general.architecture = gemma4`, `general.file_type = 2`
  (`MOSTLY_Q4_0`), `general.name = "Hf"`, 541 tensors, 18,567-char template.
- `gemma-4-E4B_q4_0-it.gguf` — 5,154,941,280 B.
- Each repo also has a `gemma-4-E{2,4}B-it-mmproj.gguf` — vision projector, skipped.

There is also a **better** QAT option, from the preferred publisher: `unsloth/gemma-4-E2B-it-qat-GGUF`
and `unsloth/gemma-4-E4B-it-qat-GGUF` ship `gemma-4-E{2,4}B-it-qat-UD-Q4_K_XL.gguf` — unsloth's Dynamic
2.0 mix over the QAT weights, self-described in the GGUF metadata as
`general.name = "Gemma-4 E2B IT (smart Q4_0, QAT-lossless)"`. These are **smaller than the plain
Q4_K_M** (2.44 GiB vs 2.89 GiB for E2B; 3.93 GiB vs 4.63 GiB for E4B) and carry the same 18,808-char
unsloth-corrected template.

**Decision: ship plain `Q4_K_M`; record the QAT UD-Q4_K_XL as a tier-2 A/B alternate.**

Rationale, stated plainly because this is the one place the brief's Step 3 ("prefer the QAT if quality
holds") and the plan's hard constraint ("Q4_K_M is the quality floor") pull in different directions:

- The QAT files report `general.file_type = 2` = `MOSTLY_Q4_0`. Whatever the filename says, the
  dominant block type is Q4_0, which is *nominally* below the stated floor.
- **But `general.file_type` is a weak discriminator, and it must not be used as one.** It is a single
  dominant-type label, so it collapses an unsloth Dynamic mix down to one number and tells you nothing
  about the per-tensor bit allocation that the mix exists to express. Concretely: the
  `UD-Q4_K_XL` file and the `UD-Q2_K_XL` file rejected in §6 **report the same
  `general.file_type = 2`**, despite differing by 434 MB on E2B and by a whole quant tier. Any rule
  that reads `file_type` alone would either accept both or reject both. The signal that actually
  tracks the bit allocation here is the **quant tier in the filename** (`Q4_K_XL` vs `Q2_K_XL`), which
  is what both §5 and §6 use as the primary criterion; `file_type` is reported for completeness only.
- The stated floor exists because "below it, small models emit malformed tool calls on a tool-driven
  agent". That is an argument about *effective* quality, and QAT-Q4_0 is specifically designed to
  match bf16 — so the QAT file plausibly clears the floor's intent while failing its letter.
- We have not measured either on a tool-calling agent workload, and this task has no device. **The
  real reason to hold the floor is that nothing has been measured**, not the metadata byte.

So the honest resolution is: take the option that unambiguously satisfies both the floor and the
publisher order (unsloth's plain Q4_K_M), and leave the QAT swap as a **one-line, pre-verified change**
— repo/revision/filename/sha256 are all in §10's tier-2 rows — for whoever runs the first real
tool-calling benchmark on device (Task 10 or the runsheet). If the QAT wins, it also saves 1.2 GiB of
download and RAM.

Rejected outright: `bartowski/google_gemma-4-E{2,4}B-it-GGUF` (real Q4_K_M and imatrix-calibrated, but
publisher order puts unsloth first and unsloth's files are smaller: 3.11 GB vs 3.46 GB for E2B);
`ggml-org/gemma-4-E{2,4}B-it-GGUF` (only Q4_0 / Q8_0 / BF16 — no K-quants at all);
`lmstudio-community/*` (not in the publisher order).

### Amendment, 2026-08-01: the swap was made — user-directed

The two Gemma catalog entries (`gemma-4-e2b-it-gguf`, `gemma-4-e4b-it-gguf`) now ship the QAT repos
(`unsloth/gemma-4-E{2,4}B-it-qat-GGUF`, `UD-Q4_K_XL`) instead of the plain `Q4_K_M` repos this section
originally decided on. **This annotates, not retracts, the decision above** — the reasoning stood on
its own merits and still does:

- The user directed this swap explicitly. It was not triggered by a benchmark result — none has been
  run (see the open item below, unchanged).
- The paragraph-by-paragraph reasoning above is **preserved as still true**, in particular the load-
  bearing sentence: **"the real reason to hold the floor is that nothing has been measured, not the
  metadata byte."** That was true when this section held the floor at plain `Q4_K_M`, and it is
  equally true now that the floor has been traded for the QAT alternate — this swap does not resolve
  the open measurement question, it just changes which unmeasured option ships. Nothing here should be
  read as "QAT was determined to be better"; it was not determined to be anything.
- The `general.file_type = 2` (`MOSTLY_Q4_0`) discriminator-weakness argument above applies exactly as
  written to the file now shipping — see that discussion rather than repeating it; the filename quant
  tier (`UD-Q4_K_XL`) remains the real signal, and it is what `selectGgufSibling`'s positive quant-token
  match now selects on for these two rows (`scripts/pin-local-models.mjs`'s `CATALOG_REPOS`).
- One concrete, measured consequence of the swap: ~1.2 GiB less combined download and resident RAM
  across the two entries (2.44 GiB vs 2.89 GiB for E2B; 3.93 GiB vs 4.63 GiB for E4B, per the sizes
  earlier in this section).
- **Open item, unchanged by this swap:** a real tool-calling benchmark on device, comparing this
  option against the plain `Q4_K_M` floor it replaced, has still not been run. See §12.

The repo/revision/filename/size/sha256 values used for the swap are §10's tier-2 rows (6 and 7),
unchanged verbatim.

---

## 6. The `wNa8o8` question (brief Step 4) — answered by opening the container

The brief said to check the **container**, not the name. Done.

**`google/gemma-4-E2B-it-qat-mobile-ct` is compressed-tensors safetensors, not `.litertlm`.** Full
file listing from the HF tree API:

```
.gitattributes 1570              model.safetensors 2671733574
README.md 29134                  model.safetensors.index.json 260111
chat_template.jinja 18569        preprocessor_config.json 511
config.json 42603                processor_config.json 1689
generation_config.json 209       tokenizer.json 32169626
tokenizer_config.json 3082
```

No `.litertlm` file, no `.task`, no `.tflite`. Its `config.json` carries
`quantization_config.quant_method = "compressed-tensors"`, `format = "pack-quantized"`,
`quantization_status = "compressed"`, `version = 0.16.1.dev7+g7087506.d20260602`,
`kv_cache_scheme = null`.

**And the recipe is mixed-bit, not a single `N`.** Reading `config_groups` directly:

| group | weight bits | strategy | input act. | output act. | # targets | example targets |
|---|---|---|---|---|---|---|
| `group_0` | **2** | channel | — | — | 2 | `model.language_model.embed_tokens`, `re:.*lm_head$` |
| `group_1` | **2** | channel | 8 | 8 | 132 | audio-tower linears |
| `group_2` | **4** | group | — | — | 1 | `model.language_model.embed_tokens_per_layer` (the PLE table) |
| `group_3` | **4** | channel | 8 | 8 | 185 | `model.language_model.layers.*.mlp.{down,gate}_proj`, attention projections |
| `group_4` | **8** | channel | 8 | 8 | 182 | `model.language_model.layers.*.per_layer_{input_gate,projection}` |

So the language-model body is **w4a8o8**, the token embedding and `lm_head` are **w2**, the per-layer
gates/projections are **w8**, and everything with activations quantized uses **a8o8**. Calling the
whole artifact "wNa8o8" is a family name for a per-tensor-group recipe, exactly as the spec
hypothesized — but the answer to "what is N" is "2, 4 and 8, depending on the tensor".

### Routing the outcome, per the brief

- **Not a `.litertlm` container** → so there is **no new `runtime: "litert-lm"` entry to propose**
  from this artifact. I checked for one anyway: searching HF for `litert-lm` / `litertlm` turns up
  only `litert-community/gemma-4-E{2,4}B-it-litert-lm` (which the existing catalog already ships),
  `litert-community/gemma-4-{12B,26B-A4B,31B}-it-litert-lm`, `google/gemma-3n-E{2,4}B-it-litert-lm`,
  and a long tail of personal re-uploads. **Google publishes no `gemma-4-*-qat-mobile-litert-lm`.**
  The mobile-QAT weights exist only as compressed-tensors safetensors (and as ONNX and transformers
  re-exports: `onnx-community/gemma-4-E2B-it-qat-mobile-ONNX`,
  `google/gemma-4-E2B-it-qat-mobile-transformers`).
- **Convertible checkpoint** → and it has in fact **already been converted**:
  `unsloth/gemma-4-E2B-it-qat-mobile-GGUF` and `unsloth/gemma-4-E4B-it-qat-mobile-GGUF` exist, with
  GGUF metadata `general.name = "Gemma-4 E2B IT (mobile wNa8o8 -> gguf)"` — an explicit,
  first-hand confirmation of both the recipe name and the conversion. **But the only weight file in
  either repo is a `UD-Q2_K_XL`** (E2B 2,186,186,784 B; E4B 3,219,532,192 B), which is a whole quant
  tier below our floor.
- The spec's reasoning that GGUF quantization is weight-only and the `a8o8` half "has nowhere to go"
  stands — nothing in either vendoring has static activation quantization.

**Caveat on how much this rejects — the two QAT repos share lineage.** The `-qat-mobile-GGUF`
Q2_K_XL is **byte-identical** to the `-qat-GGUF` Q2_K_XL: same filename
(`gemma-4-E2B-it-qat-UD-Q2_K_XL.gguf` — note it does not say "mobile"), same size, same `lfs.oid`
(`0a5bbc20…` for E2B, `79dde517…` for E4B), verified at both pinned revisions. So `-qat-mobile-GGUF`
is not a separate conversion lineage sitting alongside `-qat-GGUF`; it is a subset view of the same
artifacts. It therefore does **not** follow that the tier-2 `UD-Q4_K_XL` in `-qat-GGUF` is unrelated
to the mobile checkpoint — it may well be the Q4-tier conversion of the same weights, in which case
"no Q4 mobile-QAT conversion exists" is simply false and the tier-2 file *is* it. Which upstream
checkpoint each file derives from (`-qat-mobile-ct` vs `-qat-q4_0-unquantized`) is **not established
by anything I read**, and the GGUF metadata does not record it.

**Conclusion, with the confidence it actually warrants: the mobile-QAT route is out of scope for v1
on the strength of one fact only — the only file unambiguously labelled as the mobile conversion is a
Q2, which is below the floor.** That is sufficient to exclude it, and it is the whole argument. The
stronger claim that no Q4-tier conversion of the mobile checkpoint exists anywhere is **not**
supported; it may already be sitting in `-qat-GGUF` under a name that does not say so. Anyone running
the §5 A/B should treat that as an open question worth resolving (ask unsloth, or diff the tensors)
rather than as settled here.

---

## 7. The emulator test model (brief Step 5)

`unsloth/SmolLM2-135M-Instruct-GGUF` → `SmolLM2-135M-Instruct-Q8_0.gguf`, **144,811,072 B (138 MiB)** —
matches the brief's "~140 MB at Q8_0". Verified from the GGUF header:

```
general.architecture = llama          general.file_type = 7 (MOSTLY_Q8_0)
general.name = "SmolLM2 135M Instruct" general.size_label = 135M
llama.context_length = 8192           llama.block_count = 30
llama.embedding_length = 576          llama.vocab_size = 49152
llama.attention.head_count/_kv = 9/3   tensors = 272
tokenizer.ggml.model = gpt2           tokenizer.chat_template = 368 chars
```

Architecture is plain `llama`, present in every vendoring — support was never in question, and is now
confirmed from the artifact rather than assumed.

**One thing Task 10 must know:** the embedded chat template is 368 characters and contains **zero**
occurrences of `tools`, `tool_call`, `enable_thinking` or `<think>`. SmolLM2-135M is a
plain chat template with **no tool-calling support at all**. It is fine as a "does the runtime load,
tokenize, and stream tokens on a real Android WebView" fixture — which is what Task 10 needs — but it
**cannot** be used to test the tool-call path end-to-end. Any Android spec that asserts on tool calls
needs a different model (or a mocked engine).

Rejected: `bartowski/SmolLM2-135M-Instruct-GGUF` (publisher order); `owalsh/SmolLM2-135M-Instruct-GGUF-Split`
(multi-part, explicitly out of scope for v1).

---

## 8. Per-entry field values for Tasks 2 and 8

The brief's "Produces" contract: `id`, `hfRepo`, `revision`, `fileName`, `sizeBytes`, `sha256`,
`quant`, `contextWindow`, `toolCalling`, `thinking`.

> **How this landed (Task 11, 2026-08-01) — one correction, to the two Gemma `id`s only.** Every
> other value below shipped verbatim into `src/local-llm/catalog.ts` + `catalog-data.json`, and a
> real `npm run pin-local-models` run reproduced all five network-derived fields (`url`,
> `fileName`, `sizeBytes`, `sha256`, `revision`) byte-for-byte against the live HF API.
>
> The correction: §1 and §5 above assume these four entries **replace** the like-named LiteRT-LM
> ones ("the `qwen3-0.6b`/`qwen3-8b` entries we are replacing"). They do not — both runtimes ship
> side by side, so `gemma-4-e2b-it` / `gemma-4-e4b-it` would have collided with the existing
> LiteRT-LM entries of exactly those ids. `id` is a primary key in three independent ways (the
> `catalog-data.json` object key, the `models/<id>/<soc>/` on-disk download slot, and the id the
> `pidroid-local` provider registers with pi-ai), so the collision would have been silent, not a
> type error. The two GGUF Gemma entries therefore ship as **`gemma-4-e2b-it-gguf`** and
> **`gemma-4-e4b-it-gguf`**, with display names suffixed "(instruction-tuned, GGUF)". The Qwen pair
> needed no change: `qwen3.5-*` does not collide with the LiteRT-LM `qwen3-*`.
>
> `smollm2-135m-instruct` stayed out of the user catalog, per §7 — it is a test asset only, and
> `tests/local-llm-catalog.test.ts` asserts its absence from both `LOCAL_MODEL_CATALOG` and
> `CATALOG_REPOS`.

```
id:            "qwen3.5-0.8b"
name:          "Qwen3.5 0.8B"
hfRepo:        "unsloth/Qwen3.5-0.8B-GGUF"
revision:      "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0"
fileName:      "Qwen3.5-0.8B-Q4_K_M.gguf"
sizeBytes:     532517120
sha256:        "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517"
quant:         "Q4_K_M"
contextWindow: 32768     # see "context window" note below; native is 262144
toolCalling:   true      # <tool_call> JSON, template-embedded, upstream PEG fixture
thinking:      true      # enable_thinking, <think>/</think> — scanner already handles
requiresHfToken: false

id:            "qwen3.5-9b"
name:          "Qwen3.5 9B"
hfRepo:        "unsloth/Qwen3.5-9B-GGUF"
revision:      "3885219b6810b007914f3a7950a8d1b469d598a5"
fileName:      "Qwen3.5-9B-Q4_K_M.gguf"
sizeBytes:     5680522464
sha256:        "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8"
quant:         "Q4_K_M"
contextWindow: 32768     # native 262144
toolCalling:   true
thinking:      true
requiresHfToken: false

id:            "gemma-4-e2b-it"
name:          "Gemma 4 E2B (instruction-tuned)"
hfRepo:        "unsloth/gemma-4-E2B-it-GGUF"
revision:      "0314792d7f1f7e229411f620751375812bb9faf2"
fileName:      "gemma-4-E2B-it-Q4_K_M.gguf"
sizeBytes:     3106738272
sha256:        "740185b21d22ceb83a11c3aa62ad5842ef32c70f6096d756bbee85a1e4ec34b8"
quant:         "Q4_K_M"
contextWindow: 32768     # native 131072
toolCalling:   true      # specialized COMMON_CHAT_FORMAT_PEG_GEMMA4 parser
thinking:      true      # enable_thinking, but <|channel>thought…<channel|> delimiters — see §4
requiresHfToken: false

id:            "gemma-4-e4b-it"
name:          "Gemma 4 E4B (instruction-tuned)"
hfRepo:        "unsloth/gemma-4-E4B-it-GGUF"
revision:      "bfc15c382204943c3a8fff0c750b94ae2364d7a3"
fileName:      "gemma-4-E4B-it-Q4_K_M.gguf"
sizeBytes:     4977171584
sha256:        "85a896a047553e842f25297ee5b031d64ff30147d9c4af17b1e4b394cd1fab87"
quant:         "Q4_K_M"
contextWindow: 32768     # native 131072
toolCalling:   true
thinking:      true      # same <|channel> caveat as E2B
requiresHfToken: false

id:            "smollm2-135m-instruct"          # TEST-ONLY, do not ship in the user catalog
name:          "SmolLM2 135M Instruct (test)"
hfRepo:        "unsloth/SmolLM2-135M-Instruct-GGUF"
revision:      "9e6855bc4be717fca1ef21360a1db4b29d5c559a"
fileName:      "SmolLM2-135M-Instruct-Q8_0.gguf"
sizeBytes:     144811072
sha256:        "c4a3dd037301b6ecea31d6da37f5cd793ead920dd5ddfe6d589294628d6ce66a"
quant:         "Q8_0"
contextWindow: 8192      # native, and small enough to use as-is
toolCalling:   false     # template has no tool support at all — see §7
thinking:      false
requiresHfToken: false
```

None of the five repos is gated (`gated: false` on all five `/api/models/<repo>` responses), so
`requiresHfToken` is `false` throughout and the Settings token row stays hidden for these entries.

### The `contextWindow` field: register what we actually open, not what the model claims

The LiteRT-LM catalog learned this the hard way — `catalog.ts`'s `qwen3-0.6b` comment records that a
`contextWindow` larger than the engine's real `cache_length` made every turn error out with
"Input token ids are too long". The same trap applies here with the opposite polarity: llama.cpp's
`n_ctx` is a **runtime** parameter, so nothing forces it to match the GGUF's advertised
`*.context_length`, and the advertised values are absurd for a phone (262144 for Qwen3.5, 131072 for
Gemma 4).

**Rule for Task 8: `contextWindow` in the catalog MUST equal the `n_ctx` the provider passes to
`llama_context`.** The value above (32768) is a recommendation, not a measurement — it is comfortably
above pi's ~2700-token system prompt with room for a real conversation, and it is cheap on both
families for structural reasons (Qwen3.5 is hybrid, so only 1 layer in 4 holds a KV cache; Gemma 4
has `sliding_window: 512` and shares KV across 18–20 of its layers). Confirm the real memory cost on
device in Task 10 and adjust *both* numbers together if it does not fit.

---

## 9. Every URL opened

**crates.io / GitHub (version + architecture verification):**

- `https://crates.io/api/v1/crates/llama-cpp-sys-2`
- `https://crates.io/api/v1/crates/llama-cpp-sys-2/versions`
- `https://crates.io/api/v1/crates/llama-cpp-sys-2/0.1.146/download`
- `https://crates.io/api/v1/crates/llama-cpp-sys-2/0.1.153/download`
- `https://api.github.com/repos/utilityai/llama-cpp-rs/tags?per_page=100`
- `https://api.github.com/repos/utilityai/llama-cpp-rs/contents/llama-cpp-sys-2/llama.cpp?ref=0.1.146`
- `https://api.github.com/repos/utilityai/llama-cpp-rs/contents/llama-cpp-sys-2/llama.cpp?ref=0.1.153`
- `https://api.github.com/repos/ggml-org/llama.cpp/commits/e21cdc11a0461d8b0cbd28cc356d993bf6be7282`
- `https://api.github.com/repos/ggml-org/llama.cpp/commits/9e3b928fd8c9d14dbf15a8768b9fdd7e5c721d66`
- `https://raw.githubusercontent.com/ggml-org/llama.cpp/e21cdc11a0461d8b0cbd28cc356d993bf6be7282/tests/test-chat.cpp`
- `https://raw.githubusercontent.com/ggml-org/llama.cpp/9e3b928fd8c9d14dbf15a8768b9fdd7e5c721d66/tests/test-chat.cpp`

**Hugging Face search:**

- `https://huggingface.co/api/models?search=Qwen3.5&limit=40&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=Qwen3.6&limit=40&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=Gemma-4&limit=40&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=gemma-4-E2B&limit=40&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=gemma-4-E4B&limit=40&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=SmolLM2-135M-Instruct-GGUF&limit=20&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=litert-lm&limit=25&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=litertlm&limit=25&sort=downloads&direction=-1`
- `https://huggingface.co/api/models?search=gemma-4-E2B-it-litert&limit=25&sort=downloads&direction=-1`

**Hugging Face metadata + tree listings.** `/api/models/<repo>` gives the `sha` (the revision SHA of
`main` at the time of reading) and the `gated` flag. File listings were taken with
`/api/models/<repo>/tree/<revision>?recursive=true` — for filenames, `size` and `lfs.oid`. Initial
discovery used `/tree/main`; every listing that any value in this document depends on was then
**re-read at the pinned revision SHA**, and it is the revision-pinned read that the tables report.
Repos listed:

- `unsloth/Qwen3.5-0.8B-GGUF`, `unsloth/Qwen3.5-9B-GGUF`
- `unsloth/gemma-4-E2B-it-GGUF`, `unsloth/gemma-4-E4B-it-GGUF`
- `unsloth/gemma-4-E2B-it-qat-GGUF`, `unsloth/gemma-4-E4B-it-qat-GGUF`
- `unsloth/gemma-4-E2B-it-qat-mobile-GGUF`, `unsloth/gemma-4-E4B-it-qat-mobile-GGUF`
- `google/gemma-4-E2B-it-qat-q4_0-gguf`, `google/gemma-4-E4B-it-qat-q4_0-gguf`
- `google/gemma-4-E2B-it-qat-mobile-ct`
- `ggml-org/gemma-4-E2B-it-GGUF`, `ggml-org/gemma-4-E4B-it-GGUF`
- `bartowski/google_gemma-4-E2B-it-GGUF`, `bartowski/google_gemma-4-E4B-it-GGUF`
- `unsloth/SmolLM2-135M-Instruct-GGUF`

**Hugging Face config / template files** (`/resolve/main/...`):

- `https://huggingface.co/Qwen/Qwen3.5-0.8B/resolve/main/config.json`
- `https://huggingface.co/Qwen/Qwen3.5-9B/resolve/main/config.json`
- `https://huggingface.co/Qwen/Qwen3.6-27B/resolve/main/config.json`
- `https://huggingface.co/google/gemma-4-E2B-it/resolve/main/config.json`
- `https://huggingface.co/google/gemma-4-E4B-it/resolve/main/config.json`
- `https://huggingface.co/google/gemma-4-E2B-it-qat-mobile-ct/resolve/main/config.json`
- `https://huggingface.co/Qwen/Qwen3.5-0.8B/resolve/main/chat_template.jinja`
- `https://huggingface.co/google/gemma-4-E2B-it/resolve/main/chat_template.jinja`

**Hugging Face GGUF headers, read by HTTP `Range` request against the revision-pinned `resolve`
URL** (each of these was both range-read for its GGUF KV section and `HEAD`-checked for
`x-linked-size` / `x-linked-etag`):

- `.../unsloth/Qwen3.5-0.8B-GGUF/resolve/6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/Qwen3.5-0.8B-Q4_K_M.gguf`
- `.../unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf`
- `.../unsloth/gemma-4-E2B-it-GGUF/resolve/0314792d7f1f7e229411f620751375812bb9faf2/gemma-4-E2B-it-Q4_K_M.gguf`
- `.../unsloth/gemma-4-E4B-it-GGUF/resolve/bfc15c382204943c3a8fff0c750b94ae2364d7a3/gemma-4-E4B-it-Q4_K_M.gguf`
- `.../unsloth/SmolLM2-135M-Instruct-GGUF/resolve/9e6855bc4be717fca1ef21360a1db4b29d5c559a/SmolLM2-135M-Instruct-Q8_0.gguf`
- `.../unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf`
- `.../unsloth/gemma-4-E4B-it-qat-GGUF/resolve/8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265/gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf`
- `.../google/gemma-4-E2B-it-qat-q4_0-gguf/resolve/675cff42a74c774d6cb76f76d8eacb49b48c9b93/gemma-4-E2B_q4_0-it.gguf`
- `.../unsloth/gemma-4-E2B-it-qat-mobile-GGUF/resolve/46af839dc23aceb4b965ab640dae7fc1bea39bba/gemma-4-E2B-it-qat-UD-Q2_K_XL.gguf`

### On the hashes

The `sha256` values below come from the HF tree API's `lfs.oid` field. **For LFS-tracked files that
field *is* the sha256** — HF's Git-LFS pointer uses `oid sha256:<hex>`. Independently cross-checked
against the `x-linked-etag` header returned by a `HEAD` on each revision-pinned `resolve` URL, which
carries the same value; all seven checked entries matched exactly. Verify again after download with
`sha256sum`.

---

## 10. Ready-to-run download list

All URLs are pinned to a **revision SHA**, never `main`. Every one returned `HTTP 302` (→ CDN) on a
`HEAD` with a matching `x-linked-size`.

**Every row below is a single-file model weight.** No `mmproj-*.gguf` (vision projector, §3) and no
`mtp-*.gguf` (speculative-decoding drafter, §4) appears here or should be fetched — several of these
repos contain both, sitting next to the weights. Download exactly the filenames listed.

### Tier 1 — required. Fetch these now.

| # | prio | catalog id | repo | revision SHA | filename | size (bytes) | sha256 |
|---|---|---|---|---|---|---|---|
| 1 | **P0** | `smollm2-135m-instruct` | `unsloth/SmolLM2-135M-Instruct-GGUF` | `9e6855bc4be717fca1ef21360a1db4b29d5c559a` | `SmolLM2-135M-Instruct-Q8_0.gguf` | 144811072 | `c4a3dd037301b6ecea31d6da37f5cd793ead920dd5ddfe6d589294628d6ce66a` |
| 2 | **P0** | `qwen3.5-0.8b` | `unsloth/Qwen3.5-0.8B-GGUF` | `6ab461498e2023f6e3c1baea90a8f0fe38ab64d0` | `Qwen3.5-0.8B-Q4_K_M.gguf` | 532517120 | `bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517` |
| 3 | **P1** | `gemma-4-e2b-it` | `unsloth/gemma-4-E2B-it-GGUF` | `0314792d7f1f7e229411f620751375812bb9faf2` | `gemma-4-E2B-it-Q4_K_M.gguf` | 3106738272 | `740185b21d22ceb83a11c3aa62ad5842ef32c70f6096d756bbee85a1e4ec34b8` |
| 4 | **P2** | `gemma-4-e4b-it` | `unsloth/gemma-4-E4B-it-GGUF` | `bfc15c382204943c3a8fff0c750b94ae2364d7a3` | `gemma-4-E4B-it-Q4_K_M.gguf` | 4977171584 | `85a896a047553e842f25297ee5b031d64ff30147d9c4af17b1e4b394cd1fab87` |
| 5 | **P2** | `qwen3.5-9b` | `unsloth/Qwen3.5-9B-GGUF` | `3885219b6810b007914f3a7950a8d1b469d598a5` | `Qwen3.5-9B-Q4_K_M.gguf` | 5680522464 | `03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8` |

> **Superseded for rows 2 and 5, 2026-08-03 — see §3's amendment.** The two Qwen rows now ship the
> **MTP-bundled** builds (`unsloth/Qwen3.5-{0.8B,9B}-MTP-GGUF` @ `cf8a611f…` / `9716a636…`, 549698976
> B / 5868826976 B, `ac7c9d7a…` / `e8dd9481…`). Rows 2 and 5 below are preserved as the historical
> record of what was locked on 2026-08-01, exactly as rows 3 and 4 are for the Gemma QAT swap (§5's
> amendment). Filenames and quant are unchanged; only repo, revision, size and hash moved. Rows 2/5 and
> the tier-1 total are therefore **no longer what ships** — read them as history.

**Tier 1 total: 14,441,760,512 bytes = 13.45 GiB (14.44 GB).**

Disk budget, measured rather than assumed — `df --output=avail -B1 /home` on this machine
(2026-08-01) reports **22,384,607,232 bytes available (20.85 GiB / 22.38 GB)**. Tier 1 leaves
**7,942,846,720 B = 7.40 GiB (7.94 GB)** free. The **~18 GB ceiling is a controller-supplied advisory
from the task dispatch, not a measurement**; tier 1 is under it either way.

Priorities, if the budget has to be trimmed: **P0** unblocks Task 10 and gives a real tool-calling
model at 0.5 GB — fetch these two first, they cost 0.63 GiB combined and unblock nearly all
development. **P1** is the one Gemma needed to exercise the `COMMON_CHAT_FORMAT_PEG_GEMMA4` parser and
the `<|channel>` thinking-delimiter fix. **P2** are the large-model parity entries — nice to have, and
the first two to drop if disk gets tight.

### Tier 2 — optional. QAT A/B alternates for the Gemma entries (see §5).

Do **not** fetch these unless someone is running the QAT-vs-PTQ tool-calling comparison. They are a
drop-in swap for rows 3 and 4, not an addition to the catalog.

| # | catalog id it replaces | repo | revision SHA | filename | size (bytes) | sha256 |
|---|---|---|---|---|---|---|
| 6 | `gemma-4-e2b-it` | `unsloth/gemma-4-E2B-it-qat-GGUF` | `66a399f68ddd113b06dff02fca9523e55465d11d` | `gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf` | 2620370976 | `e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889` |
| 7 | `gemma-4-e4b-it` | `unsloth/gemma-4-E4B-it-qat-GGUF` | `8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265` | `gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf` | 4215695776 | `df0fd4ee07072c607c29a0a1cb4f98918426cca12f45a2776bdd6ee6d09a4de3` |

Tier 2 adds 6,836,066,752 bytes (6.37 GiB). **Tier 1 + Tier 2 = 21,277,827,264 bytes = 19.82 GiB
(21.28 GB)**, which **exceeds the ~18 GB advisory ceiling** and would leave only
**1,106,779,968 B = 1.03 GiB (1.11 GB)** of the measured 22.38 GB free — effectively nothing. Swap
rather than add: fetch tier 2 only in place of the corresponding tier-1 Gemma row, or after tier 1
has been consumed.

### Pinned `resolve` URLs

```
# Tier 1 — P0
https://huggingface.co/unsloth/SmolLM2-135M-Instruct-GGUF/resolve/9e6855bc4be717fca1ef21360a1db4b29d5c559a/SmolLM2-135M-Instruct-Q8_0.gguf
https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/Qwen3.5-0.8B-Q4_K_M.gguf
# Tier 1 — P1
https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/0314792d7f1f7e229411f620751375812bb9faf2/gemma-4-E2B-it-Q4_K_M.gguf
# Tier 1 — P2
https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/bfc15c382204943c3a8fff0c750b94ae2364d7a3/gemma-4-E4B-it-Q4_K_M.gguf
https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf
# Tier 2 — optional QAT A/B
https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf
https://huggingface.co/unsloth/gemma-4-E4B-it-qat-GGUF/resolve/8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265/gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf
```

### Copy-pasteable fetch + verify

```bash
set -e
DEST="${DEST:-$HOME/pidroid-gguf}"
mkdir -p "$DEST" && cd "$DEST"

fetch() { # repo revision filename sha256
  echo "==> $3"
  curl -L --fail --retry 5 --retry-delay 5 -C - \
    -o "$3" "https://huggingface.co/$1/resolve/$2/$3"
  echo "$4  $3" | sha256sum -c -
}

# Tier 1 — P0 (0.63 GiB): unblocks Task 10 + first real tool-calling model
fetch unsloth/SmolLM2-135M-Instruct-GGUF 9e6855bc4be717fca1ef21360a1db4b29d5c559a \
  SmolLM2-135M-Instruct-Q8_0.gguf c4a3dd037301b6ecea31d6da37f5cd793ead920dd5ddfe6d589294628d6ce66a
fetch unsloth/Qwen3.5-0.8B-GGUF 6ab461498e2023f6e3c1baea90a8f0fe38ab64d0 \
  Qwen3.5-0.8B-Q4_K_M.gguf bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517

# Tier 1 — P1 (2.89 GiB)
fetch unsloth/gemma-4-E2B-it-GGUF 0314792d7f1f7e229411f620751375812bb9faf2 \
  gemma-4-E2B-it-Q4_K_M.gguf 740185b21d22ceb83a11c3aa62ad5842ef32c70f6096d756bbee85a1e4ec34b8

# Tier 1 — P2 (9.92 GiB)
fetch unsloth/gemma-4-E4B-it-GGUF bfc15c382204943c3a8fff0c750b94ae2364d7a3 \
  gemma-4-E4B-it-Q4_K_M.gguf 85a896a047553e842f25297ee5b031d64ff30147d9c4af17b1e4b394cd1fab87
fetch unsloth/Qwen3.5-9B-GGUF 3885219b6810b007914f3a7950a8d1b469d598a5 \
  Qwen3.5-9B-Q4_K_M.gguf 03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8

echo "Tier 1 complete: 14,441,760,512 bytes (13.45 GiB)"
```

---

## 11. Corrections to `docs/superpowers/specs/2026-07-31-local-llm-llama-cpp-design.md`

The spec's "Which models, and from where" and "`wNa8o8`" sections are marked unverified. Findings
that change them:

1. **"a 3.6 would need its architecture confirmed present before being chosen"** — the architecture
   check passes trivially: Qwen3.6 ships `model_type: "qwen3_5"` / `Qwen3_5ForConditionalGeneration`
   and converts to GGUF arch `qwen35`, present in both candidate vendorings. The reason we ship 3.5 is
   that **no Qwen3.6 model exists below 27B**. Replace the architecture caveat with a size caveat.
2. **"Gemma 4's E2B is 2.3B effective of 5B total"** — close, and directionally right, but the GGUFs
   themselves report `general.size_label = 4.6B` (E2B) and `7.5B` (E4B). Use those.
3. **"Google's `-qat-mobile-ct` naming suggests compressed-tensors"** — **confirmed**. It is
   compressed-tensors `pack-quantized` safetensors, no `.litertlm` anywhere, and Google publishes no
   litert-lm build of the mobile QAT. So the "propose it as a `runtime: "litert-lm"` entry" branch of
   the plan does not fire.
4. **wNa8o8's `N`** — it is not one number. The recipe is per-tensor-group: **w2** (token embeddings,
   `lm_head`, audio tower), **w4** (language-model MLP/attention projections, PLE table), **w8**
   (per-layer gates/projections), with **a8o8** on every group that quantizes activations. The spec's
   general framing (a training/export property, orthogonal to the container, whose `a8o8` half cannot
   survive GGUF conversion) is correct.
5. **The pre-converted mobile-QAT GGUF exists** — `unsloth/gemma-4-E{2,4}B-it-qat-mobile-GGUF`, GGUF
   `general.name = "Gemma-4 E2B IT (mobile wNa8o8 -> gguf)"` — but the only file unambiguously
   labelled as that conversion is a **`UD-Q2_K_XL`**, below our floor. The spec should record this as
   checked-and-excluded-for-v1, while keeping open the narrower question §6 raises: the `-qat-GGUF`
   and `-qat-mobile-GGUF` repos share a byte-identical Q2_K_XL, so a Q4-tier conversion of the same
   mobile weights may already exist under a name that does not say "mobile".
6. **"Qwen3.5-4B and `google-gemma-4-31B-it` both have [a `test-chat.cpp` fixture]"** — confirmed at
   both candidate submodule commits, and both are driven through the PEG tool-call tester.
7. **New, not in the spec: Qwen3.5 is a hybrid recurrent architecture**, and the `n_rs_seq`
   recurrent-state rollback API needed to reuse a Qwen3.5 context across turns **exists only in
   `llama-cpp-sys-2` 0.1.153+**. This belongs in the spec's runtime section as well as in Task 4's
   inputs.

---

## 12. Open items this task deliberately did not settle

- **No model was actually run.** Everything here is metadata verification (GGUF headers, configs,
  templates, vendored C++ sources). Loading, tokenizing, generating, and tool-calling on a real device
  are Task 10's job. A GGUF whose `general.architecture` is in the enum is *necessary*, not
  *sufficient*.
- **QAT vs PTQ for Gemma 4 is unmeasured** (§5). Tier-2 rows exist so the comparison is a download
  away.
- **Which upstream checkpoint each unsloth QAT GGUF derives from is not established** (§6). The
  `-qat-GGUF` and `-qat-mobile-GGUF` repos share a byte-identical Q2_K_XL, so the tier-2 `UD-Q4_K_XL`
  may or may not be a Q4-tier conversion of the `-qat-mobile-ct` weights. Nothing I read records the
  provenance. Resolve it before making any claim about mobile-QAT availability.
- **`contextWindow: 32768` is a recommendation, not a measurement** (§8). Confirm KV-cache cost on
  device before Task 8 freezes it.
- **`<|channel>` / `<channel|>` are not in `src/agent/local-llm/response-text-scanner.ts`** (§4).
  Gemma 4 thinking will
  render as answer text until they are added; this also affects the existing LiteRT-LM Gemma entries.
