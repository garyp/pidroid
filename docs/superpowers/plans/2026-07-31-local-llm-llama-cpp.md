# llama.cpp Local-LLM Runtime Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Run GGUF models on-device via llama.cpp alongside the existing LiteRT-LM engine, selected per catalog entry, with real tool calling.

**Architecture:** A second engine inside the existing `tauri-plugin-local-llm`, written in the plugin's own Rust core (no Kotlin, no JNI, no new Gradle module) using `llama-cpp-2`. Both engines share one lock so only one model is ever resident. The runtime is a catalog field, so it is known before download; the wire `LlmEvent` union is unchanged, so `event-adapter.ts` and `request-mapping.ts` need no edits.

**Tech Stack:** Rust (`llama-cpp-2` `=0.1.153`, `llama-cpp-sys-2` `=0.1.153`, `self_cell`, `cc`, plus our own `extern "C"` shim over `common_chat_*`), Tauri 2 plugin, TypeScript/React, vitest, Playwright, Android NDK + CMake.
*(Corrected as an outcome of Task 4 — the original text said 0.1.146. See the version-choice decision below.)*

**Spec:** [`../specs/2026-07-31-local-llm-llama-cpp-design.md`](../specs/2026-07-31-local-llm-llama-cpp-design.md)
**Build evidence (read §2 and §6 before Task 5):** [`../decisions/2026-07-31-llama-cpp-android-build-spike.md`](../decisions/2026-07-31-llama-cpp-android-build-spike.md)
**Version choice (read §5 and §7 before Task 6):** [`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md)
**Locked model catalog (read before Task 8):** [`../decisions/2026-08-01-llama-cpp-model-catalog.md`](../decisions/2026-08-01-llama-cpp-model-catalog.md)

---

## Execution status — as of 2026-08-01

> ### UPDATE — 2026-08-03: validated on the Android emulator (first on-device run)
>
> The on-device gaps this section calls out below are now **closed**. On `emulator-5554` (x86_64,
> llama.cpp CPU backend), a freshly built debug APK ran the full `npm run test:android` suite:
> **102/102 tests, 30/30 files green** (`local-llm-llama.spec.ts` 4/4). Alongside it:
>
> - **`scripts/check-llama-shim-symbols.sh` passed against the real built APK** — `0` undefined
>   `common_chat_*`, `1379` defined ("1 library links the common_chat_* shim cleanly"). The
>   dangling-symbol trap (T5-A) is retired on a real link, not just `cargo check`.
> - Host `npm test` green at **1913/1913** on the merged tip; `tsc --noEmit` clean.
> - **One genuine bug found and fixed** (`6b0df09`): the tool round-trip drove an *unbounded*
>   `generate` (no `maxTokens` → `generate.rs`'s budget falls back to the full context). SmolLM2-135M's
>   no-EOS ramble ran ~111s (measured ~37 tok/s, 3,314 tokens and counting) past the spec's 90s
>   deadline — a false "did not reach a terminal event". Production never hits this (`worker.ts` sends
>   `maxTokens: 4096`); the direct guest-js call in the spec omitted it. Capped both round-trip turns
>   at 256, matching the cargo generate tests.
> - **On-device tool calling verified, with thinking both ON and OFF** (the item the "TOOL-CALLING
>   CAVEAT" in `local-llm-llama.spec.ts` and this section's "unverified" list both flagged). A new
>   **reusable, off-by-default spec** — `tests/android/local-llm-llama-tools.spec.ts` (`c4752e8`),
>   gated on `PIDROID_LLAMA_TOOLS_TEST` so the default suite skips it — pointed at the tool-tuned
>   **Qwen3.5-0.8B** GGUF emitted a real structured `get_time` tool_call over the WebView→Tauri-IPC
>   hop in both modes:
>   - `enableThinking:false` → `[{"type":"tool_call","name":"get_time","argsJson":"{}"},{"type":"usage",…},{"type":"done"}]`, no `thinking_delta`.
>   - `enableThinking:true` → `[{"type":"thinking_delta",…"The user wants me to call the get_time…"},…,{"type":"tool_call","name":"get_time"},…,{"type":"done"}]`.
>
>   Both in ~24s total, no abort/assert/crash. This runs through the natural PEG parse path with
>   **constrained decoding OFF** (the llama-cpp default), so it carries **zero** GGML_ASSERT risk.
>   The spec is env-gated (needs the ~532 MB model), not default CI coverage — CI ships the SmolLM2
>   default, which cannot emit tool calls. Run command in the spec's header.
> - **Constrained-decoding grammar path now ALSO verified on-device** (`c4752e8`'s third test, `0f95950`).
>   With `constrainedDecoding:"on"` the lazy grammar arms on the live decode thread — the
>   `GGML_ASSERT(!stacks.empty())` abort-past-`catch_unwind` path (`generate.rs:285-303`) that is the
>   whole reason the llama-cpp default is `"off"`. On `emulator-5554` against Qwen3.5-0.8B it armed and
>   triggered (logcat `Grammar triggered on regex: '<tool_call>`), produced a clean structured
>   `get_time` tool_call, and did **not** abort (no `GGML_ASSERT`/`SIGABRT`). The abort risk did not
>   materialize on-device; that gap is closed. (Still bounded to Qwen3.5-0.8B + this prompt — a Gemma-4
>   grammar or a rejection-forcing prompt remains untried, but the process-abort hazard itself is retired.)

**Branch:** `claude/local-llm-llama-cpp-2f5ksi` (pushed). **Tasks 1-10 complete. Whole-branch
final review returned "safe to merge."**

Executed with superpowers:subagent-driven-development: an implementer subagent per task, a
spec+quality review after each, a fix loop, and a scoped re-review of every fix, followed by a
whole-branch final review across all ten tasks together. The per-task briefs, implementer reports
and progress ledger live in `.superpowers/sdd/<plan-basename>/`, which is **git-ignored and does
not transfer between machines** — everything load-bearing has been folded into this document and
the two decision docs linked above.

| Task | State | Commit(s) |
|---|---|---|
| 1. Research and lock the model catalog | ✅ complete, review clean | `b81d79c`, `24250b2` |
| 2. Runtime dimension in the catalog | ✅ complete, review clean | `a00e25a` |
| 3. Wire protocol and engine dispatch | ✅ complete, review clean | `4c5c54f`, `f66e00d` |
| 4. Decide the crate version | ✅ complete | `126189e`, `d176f83` |
| 5. llama.cpp dependency, toolchain, model loading | ✅ complete, review clean | `ea42472`..`377be95` (fixes `ef6093b`, `5f529cd`, `377be95`) |
| 6. Generation — templating, tool calls, streaming | ✅ complete, review clean after 2 fix rounds | `ebcada5`..`65a3d7f` (fix rounds `8abd683`, `65a3d7f`) |
| 7. Provider wiring | ✅ complete, review clean after 1 fix round | `056afb8`, `15267de` |
| 8. GGUF support in the pin script | ✅ complete, review clean after 1 fix round | `92a51dd`, `c5ade53` |
| 9. Settings UI and the cross-tab journey | ✅ complete, review clean after 1 fix round | `e76a5c7`, `ec7951a` |
| 10. Android emulator coverage and documentation | ✅ complete, review clean after 1 fix round; **validated on `emulator-5554` 2026-08-03** (suite 102/102 + shim guard + on-device tool_call — see the UPDATE at the top of this section), after one fix (`6b0df09`) | `a4f747b`, `5ebfbe1`, `6b0df09` |
| 11. Ship the four GGUF catalog entries + close both must-precede blockers | ✅ complete | this commit |

**Whole-branch final review (opus), after all ten tasks: "merge after one fix wave."** It confirmed
the runtime-resolution bug family closed (every `.runtime` read in `src/` enumerated, no fifth
instance), dormancy verified end to end, and test-suite integrity spot-checked by mutation on 4
areas. It found 3 cross-task issues no single task's review could see, plus one already-known
must-fix (the vacuous blocklist mutation-test assertion, see the triage table below) — all 4 landed
in one fix wave, `5ebfbe1..929eb0d`. Scoped re-review re-ran every mutation itself (including
reverting the runtime-resolution fix two different ways) and confirmed **MERGE VERDICT: SAFE TO
MERGE.**

### The feature shipped dormant through Task 10 — SUPERSEDED by Task 11

> **Read this first.** Everything in this subsection describes the state of Tasks 1–10, and Task 11
> ended it deliberately. `src/local-llm/catalog.ts` now ships four real `runtime: "llama-cpp"`
> entries — `qwen3.5-0.8b`, `qwen3.5-9b`, `gemma-4-e2b-it-gguf`, `gemma-4-e4b-it-gguf` — pinned by
> HF revision SHA from `docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md` §10.
> Dormancy was the reason the on-device gap below was acceptable to merge, so it no longer is:
> the two blockers named as must-precede-the-first-entry were closed in the same change (see the
> table above), and everything else in `docs/architecture/local-llm.md`'s "What remains unverified"
> is now a live gap on a shipping path, still unreachable from this environment (no KVM).
>
> The constraint below ("existing catalog entries stay `litert-lm`") still holds in its literal
> form: the four LiteRT-LM entries were not touched. The Gemma pair's llama-cpp ids carry a `-gguf`
> suffix precisely because of that — `id` is a primary key three ways (the `catalog-data.json`
> object key, the `models/<id>/<soc>/` download slot, and the registered pi-ai model id), so the
> decision doc's ids, written assuming these entries REPLACED the like-named litert-lm ones, would
> have collided.

**Every shipping catalog entry stays `runtime: "litert-lm"`.** The only `runtime: "llama-cpp"`
entry anywhere in `src/local-llm/catalog.ts` is a single E2E fixture gated behind
`import.meta.env.PIDROID_E2E === "1"` (set only by `playwright.config.ts`'s webServer command; a
production build's Vite define bakes it to `""`, so the branch has zero effect on what a real
device downloads or runs). This is the load-bearing fact that makes the on-device gap below
acceptable to merge: nothing a shipping build does today exercises the llama.cpp engine at all.

**Nothing on this branch ran on a real device.** _(SUPERSEDED 2026-08-03 — see the UPDATE at the
top of this section; the full `test:android` suite, the shim-symbol guard against a real APK, and an
on-device Qwen3.5 tool_call have since run on `emulator-5554`. The text below is the 2026-08-01
state, kept for history.)_ No task had emulator/KVM access in its
environment. What DID run and pass, repeatedly, across the branch:

- `cargo check --target aarch64-linux-android` and `cargo check --target x86_64-linux-android`
  (both re-verified in this documentation session: clean, 0 errors)
- 57 Rust tests (`cargo test -p tauri-plugin-local-llm`), including env-gated runs against two real
  GGUFs (SmolLM2-135M-Instruct and Qwen3.5-0.8B, both downloaded and sha256-verified) when
  `PIDROID_GGUF_TEST_MODEL` was set by hand
- 196 files / 1894 JS tests (`npm test`, re-verified in this session)
- `npm run build`
- targeted Playwright, including `tests/e2e/local-model-runtime-journey.spec.ts`

What did NOT run:

- `tests/android/local-llm-llama.spec.ts` (737 lines, Task 10) has never executed — only
  type-checked and hand-reviewed against `models.rs`/`lib.rs`'s wire shapes
- `scripts/check-llama-shim-symbols.sh` has never run against a real built APK
- the real Tauri IPC hop for the new `plugin:local-llm` fields, ARM decode throughput/RSS, and the
  foreground service's interaction with `LlamaCppEngine::generate`'s dedicated decode thread are
  all unverified

`docs/architecture/local-llm.md`'s **"What remains unverified (llama.cpp runtime)"** section (near
the end of that document) is the detailed, current version of this list — cross-reference it rather
than re-deriving it; it is kept in sync with this branch and is more precise on each point than a
summary here can be.

### Two risks that must close before the first `llama-cpp` catalog entry ships — BOTH CLOSED (Task 11)

> **Status: both closed**, in the same change as the four GGUF catalog entries, as required.
> 1. `llama_cpp_engine::tests::load_releases_the_previous_model_before_attempting_the_new_one` —
>    unconditional, no GGUF and no env var. It occupies the slot by writing `model_path` and
>    registering a real in-flight job (both private, same module), then loads a path that does not
>    exist: nothing after `Model::load` can run, so observing the release's effects at all proves
>    it ran first. Mutation-verified — deleting `self.release()?` gives `57 passed; 1 failed` with
>    no env var set.
> 2. `constrained_decoding_enabled_for(runtime, request)` in `generate.rs` — `"auto"` (the default,
>    and what an absent field means) now resolves to `false` for `Runtime::LlamaCpp` and stays
>    `true` for `Runtime::LitertLm`. `"on"`/`"off"` are unchanged on both. Not a Settings default,
>    as prescribed. The whole 3x2 table is pinned by one exact-comparison test, plus a second test
>    that this module's decode path really routes through the llama-cpp key.
>
> The original write-up follows, unedited, for the reasoning.

These are the two items from the deferred-findings triage (full table below) that will actually
bite whoever adds the first real `llama-cpp` entry to the shipping catalog. Both are already
documented in code/architecture docs; they are called out here so they are not just one row in a
long table.

1. **The release-before-load OOM invariant has no CI coverage.** The one Critical invariant Task 5
   added — release the previous model before loading the next, so two multi-gigabyte engines are
   never resident at once — is asserted only inside the env-gated real-GGUF test
   (`loads_a_real_gguf_when_one_is_configured` in `llama_cpp_engine.rs`). **Nothing in CI sets
   `PIDROID_GGUF_TEST_MODEL`**, so that test SKIPs and reports `ok` (re-verified in this session:
   `cargo test -p tauri-plugin-local-llm` → "57 passed" with the skip message printed but the run
   still green). Deleting `self.release()?` from `llama_cpp_engine.rs` leaves the full suite green
   without the env var, and only goes red with it set. **Must close before the first `llama-cpp`
   catalog entry ships** — a tiny fixture GGUF or a fake-engine-level seam (the dispatcher half is
   already covered unconditionally by `engine.rs`'s fake-engine tests; only `LlamaCppEngine`'s own
   same-runtime reload path is uncovered).
2. **`GGML_ASSERT(!stacks.empty())` is on a live path and `abort()`s past `catch_unwind`.** Task 6's
   fix round armed the lazy grammar for real (it was previously a silent no-op — see the trigger
   dropping defect below); a grammar rejecting the text that follows a trigger now hits
   `llama-grammar.cpp:940`'s `GGML_ASSERT(!stacks.empty())`, which calls `abort()`. No
   `catch_unwind` in Rust can intercept a C `abort()`; it kills the process, not just the turn. The
   prescribed fix is a **runtime-keyed gate inside `constrained_decoding_enabled`** (in
   `generate.rs`) — e.g. default OFF for `runtime: "llama-cpp"` until the grammar-armed path is
   exercised on device — **landed in the SAME commit as the first `llama-cpp` catalog entry, not as
   a Settings-default tweak.** Documenting this (Task 10) was judged sufficient for now, since no
   shipping entry is `llama-cpp` and the risk is unobservable today; see
   `docs/architecture/local-llm.md`'s "llama.cpp's own constrained decoding" and "What remains
   unverified" sections for the full mechanics.

### What Task 4 changed about this plan

Task 4 was a decision gate, and it **overturned the plan's default**. The plan originally specified
pinning `=0.1.146` — the last release with the OpenAI-compat tool-calling API — as the fallback if a
shim spike failed. The spike **succeeded**, and further evidence made the pin actively harmful:

- **No replacement API exists.** Verified against published 0.1.153, the crate repo's unreleased
  `main`, and upstream llama.cpp (whose C API still offers only role/content
  `llama_chat_apply_template`; `common/chat.h` is C++-only). Restoring it was proposed in **PR #1048
  and declined** ("tool calling can be handled in rust… my instinct is not to merge this"). We own
  this FFI in *either* version, so the pin buys nothing.
- **The shim links and runs** on host and `aarch64-linux-android`, as both bin and cdylib, driving
  the full `templates_init → templates_apply` *with a tool* `→ common_chat_parse` round trip.
- **0.1.146 can never roll back a recurrent state.** Its `llama_memory_recurrent::seq_rm` returns
  `false` for any partial truncation; 0.1.153 replaces it with a bounded snapshot rollback. Qwen3.5
  is a hybrid recurrent architecture, so on 0.1.146 that door is permanently shut for both Qwen3.5
  catalog entries — which forecloses any future MTP/speculative-decoding support there.
  **Amended by Task 6:** this was originally written as "0.1.146 would have broken Step 8's
  criterion (4)". Criterion (4) turns out not to depend on it — the reuse strategy never requests a
  rollback, and no affordable `n_rs_seq` would cover Qwen3.5's template divergence. See §10 of the
  version-choice decision doc. The version decision is unaffected; 0.1.146's missing tool-calling
  FFI is on its own sufficient.

**Do not re-litigate this by pinning 0.1.146 to "get the old API back".** Task 6's original code
blocks (which called the deleted API) are preserved inside `<details>` elements marked superseded,
for auditability only — they are not instructions.

### Verified by Task 5, on real artifacts

- Three real GGUFs load on the host: SmolLM2-135M, Qwen3.5-0.8B, Qwen3.5-9B. No failures.
- `cargo check --target aarch64-linux-android` passes in ~48 s cold, including the full CMake stage.
- 15 Rust tests green, including `chat_shim_links_and_round_trips` (the real host round trip).
- The T5-A dangling-symbol guard reports `0` undefined / `1254` defined `common_chat_*` on a real
  aarch64 cdylib, and is wired into `posttest:android:build` / `postbuild:apk` so it re-runs.
- `n_rs_seq` was set to 2 here, from measurement: each recurrent-state snapshot costs **19.3 MiB**
  on Qwen3.5-0.8B and **50.3 MiB** on the 9B, so a naive `32` would cost 636 MiB / 1.6 GB before
  decoding a single token. Non-recurrent models are clamped to 0 and pay nothing.
  **Superseded by Task 6: `N_RS_SEQ` is now `0`.** Task 6 measured that the append-only reuse
  strategy never requests a rollback at all, that no affordable value would cover Qwen3.5's
  template divergence anyway, and that the mechanism's real consumer is MTP/speculative decoding
  (`common_params_speculative::need_n_rs_seq()`, `common/common.h:364`), which this runtime does not
  support in v1. Measured saving on the 0.8B: `CPU RS buffer size` 57.80 MiB -> 19.27 MiB. See §10
  of the version-choice decision doc; when MTP lands, derive the value from the load request rather
  than restoring a constant.

### Open items carried forward — post-review status

This section originally listed 7 items written as each task landed. By the time of the
whole-branch final review, 5 of the 7 were resolved by later tasks or by the final fix wave; they
are kept here (marked RESOLVED) rather than deleted, so the history of what closed them is not
lost. The genuinely still-open items are last.

1. ~~`npm run test:android` is RED until Task 7 threads `runtime`~~ — **RESOLVED by Task 7**
   (`056afb8`, `15267de`). Both `local-model-provider.ts` call sites and both eval'd
   `mod.loadModel(...)` sites in the Android spec now carry `runtime`/`contextSize`; Task 7's review
   independently confirmed no other raw `load_model` payload exists anywhere under `tests/android/`.
2. ~~PR CI will not catch that~~ — moot now that item 1 is resolved. The underlying CI-structure
   fact still holds and matters for a different reason: `android.yml`/`playwright.yml` run on
   nightly cron and manual dispatch only, and **nothing in any CI job — nightly or PR — sets
   `PIDROID_GGUF_TEST_MODEL`**, which is exactly the gap behind headline risk 1 above.
3. **Still true, informational:** host CI now builds llama.cpp, because the dependency table covers
   `target_os = "linux"`. `cmake` / `ninja-build` / `libclang-dev` were added to `_fast-suite.yml`'s
   rust job and both `android-build.yml` jobs — without libclang, bindgen fails outright. That job's
   `timeout-minutes: 20` is closer to the wire on a cold, uncached runner than it used to be.
4. ~~`LocalModelVariant.runtime` is currently inert~~ — **RESOLVED, decided and implemented in
   Tasks 8-9.** `runtimeForSlot(entry, soc)` and the analogous `backendsForSlot(entry, soc)`
   (`src/local-llm/catalog.ts`) resolve a *slot's own* runtime/backends — parent's field for
   `"portable"` or a soc with no matching variant, the variant's own field otherwise — and every
   consumer (`modelRelativePath`, `orphan-sweep.ts`'s mismatch check, the Settings runtime badge,
   the wire-payload `runtime` sent to `load_model`, and the per-slot error-message runtime) now
   goes through one of these two helpers. This closed a whole bug *family*: reviewers found and
   fixed four separate instances of code reading the parent's `.runtime` where a slot's was needed
   (Task 9's original badge, Task 9's fix-round `backendsForSlot`, and — last, in the whole-branch
   final fix wave `929eb0d` — `describeLoadError`/`toReadableStreamError`'s `UNSUPPORTED_PLATFORM`
   text). The whole-branch review re-audited `src/` for a fifth instance and found none.
5. **Still open, accepted residual in the engine swap:** after a failed cross-runtime unload, the
   swap aborts and the Rust slot is left empty (this abort behavior itself was added by Task 3,
   `f66e00d` — before this item was first written), but the Kotlin engine may still hold its
   weights, since only its own `unload()` releases them and that is exactly the call that failed.
   Retrying `load_model("litert-lm")` self-heals (the Kotlin host's own `loadModel` releases its
   previous model first); retrying `"llama-cpp"` constructs a Rust-native engine alongside the
   orphaned Kotlin one. Documented in `engine.rs`'s `load_into_slot` doc comment ("Ordering, and why
   each step is where it is"); the user sees an attributable error first ("could not release the
   resident … model before switching to …"). This is the accepted cost of never putting a
   failed-unload engine back in the slot, and no task on this branch changed that trade-off.
6. ~~Two deferred minors from Task 3's review~~ — **RESOLVED.** The `litertlm_engine.rs` field whose
   doc comment was stale (cache "cleared on unload" vs. actually cleared at the start of both `load`
   and `unload`) no longer exists — the whole-branch final fix wave (`929eb0d`) deleted it outright
   along with the dead `supports_speculative_decoding` trait method, per that method's own
   `#[allow(dead_code)]` "delete when the llama.cpp work is finished" note (itself a cross-task
   finding only the whole-branch review could see, spanning Task 3 → Task 10). The
   generate-must-return-promptly contract now also has a short pointer directly on
   `LocalLlmEngine::generate`'s doc comment (`engine.rs`), not only on `LocalLlm`'s struct doc.
7. **Still open, low severity:** `use_mmap` / `use_mlock` / `n_gpu_layers` are plumbed through
   `ModelLoadParams` per the specified interface, but the engine still passes `None` for all three
   (`llama_cpp_engine.rs`). No caller has appeared across Tasks 5-10. Delete them if none appears
   before the first real `llama-cpp` catalog entry, or wire them if device tuning needs them.

### Deferred-findings triage — whole-branch final review

Tasks 5-9's reviews parked 14 minor findings rather than blocking on them (4 + 4 + 1 + 3 + 2 —
see the per-task sections below for the full text of each). The whole-branch final review re-read
all 14 together and ruled on each: which are genuinely safe to ship dormant with, and which
actually need to close before the first real `llama-cpp` catalog entry lands. Ordered by how much
it would hurt if ignored:

| # | Finding (task) | Ruling | Why |
|---|---|---|---|
| 1 | Release-before-load OOM invariant asserted only in an env-gated test; CI never sets `PIDROID_GGUF_TEST_MODEL` (Task 5) | **Must fix before first `llama-cpp` catalog entry** | Deleting `self.release()?` leaves the full suite green without the env var; nothing in CI would catch a real regression of the one Critical memory invariant. |
| 2 | `GGML_ASSERT(!stacks.empty())` now on a live path, `abort()`s past `catch_unwind` (Task 6) | **Must fix (runtime-keyed gate) before first `llama-cpp` catalog entry**, landed in the same commit — not a Settings-default tweak | A grammar rejecting post-trigger text kills the whole process, not just the turn; documenting it (Task 10) was sufficient only because nothing ships `llama-cpp` yet. |
| 3 | MTP-drafter blocklist regex requires a trailing `-`, so root-level `mtp_x-Q8_0.gguf` / `mtp.x-Q8_0.gguf` bypass it; `m-Q4_K_M-XL.gguf` substring-matches `Q4_K_M` (Task 8) | Deferred | Not reachable on any currently pinned repo; the exact trap this guard was built for (`gemma-4-e2b-it`'s `MTP/mtp-gemma-4-E2B-it-Q8_0.gguf`) is closed and re-verified live against huggingface.co. |
| 4 | `llama_sampler_sample`'s early return (backend-sampler path) skips `accept`, so "sample always accepts" is conditionally, not unconditionally, true (Task 6) | Deferred | Unreachable today — the engine installs no backend sampler; revisit if one is ever added. |
| 5 | An unrecognized upstream grammar-trigger enum value fails the turn at runtime rather than failing the build (Task 6) | Deferred | Acceptable failure mode — surfaces as one bad turn, not silent corruption or a process abort. |
| 6 | `use_mmap`/`use_mlock`/`n_gpu_layers` plumbed through `ModelLoadParams` but always `None` (open item 7 above) | Deferred | No caller has appeared through Task 10; revisit when device tuning needs them. |
| 7 | Revision propagation from `catalog-data.json` into `LocalModelEntry` is untested (Task 8) | Deferred | Mechanical fix — `buildCatalog` already takes injectable data, so closing this needs only a test, no design change. |
| 8 | `tests/local-model-provider.test.ts` test 4 mutates the shared mocked `LOCAL_MODEL_CATALOG` in place (Task 7) | Deferred | Safe today (`finally`-restore + file-sequential test runs); a clean fix needs a DI/mocking restructure, not a quick patch. |
| 9 | `modelKey` regression guard can't actually distinguish the two key shapes it claims to guard, because both fixtures' `soc` values already differ (Task 9) | Deferred | Reported honestly by the implementer as a documented weak guard, not a false claim; needs a better fixture, not new code. |
| 10 | `scripts/android-env.sh`'s `CMAKE_GENERATOR=Ninja` export is unguarded and shell-global; if `ninja` is absent, CMake now hard-fails instead of falling back to Unix Makefiles (Task 5) | Deferred | A one-line `command -v ninja` guard closes it; not hit in this repo's CI or the standard setup path, which always installs ninja first. |
| 11 | Truncated-GGUF-file test fixture uses a fixed filename under `temp_dir()` (Task 5) | Deferred | Collision only under concurrent same-crate test runs, which this repo's test runner does not do. |
| 12 | `scripts/android-env.sh`'s comment listing "workflows that install ninja without sourcing it" omits `_fast-suite.yml`'s rust job (Task 5) | Deferred | Doc-accuracy only, no behavioral effect. |
| 13 | Vacuous mutation-test assertion: deleting the mmproj-/mtp- blocklist entirely still left all 60 pin-script tests green, because the *ambiguous-match* fallback error also contains the string `"Q4_K_M"` that the test asserted on (Task 8) | **RESOLVED** — landed in the whole-branch final fix wave (`5ebfbe1..929eb0d`) | This was the review's "one blocker": the guard against Task 8's most dangerous finding (silently pinning an MTP drafter as model weights) had no load-bearing test. Assertion tightened to `/no \.gguf sibling matched/`, which the mutation now actually catches. |
| 14 | Plan's own execution-status table had two duplicate "Provider wiring" rows (Task 6) | **RESOLVED** — this documentation pass | Cosmetic; folded into the table update above. |

Three more findings surfaced only from the whole-branch view (no single task's diff could see them)
and are not part of the 14 above; all three landed in the same final fix wave (`929eb0d`):

- The dead `supports_speculative_decoding` trait method and its litert-lm-only cache field
  outlived the "delete it when the llama.cpp work is finished" comment attached to their
  `#[allow(dead_code)]` — closed by deleting both (folds into open item 6's resolution above).
- Three places in `docs/architecture/local-llm.md`, `catalog.ts` and `local-model-provider.ts`
  claimed **both** engines verify GGUF magic bytes at load time. `LiteRtLmEngineHost.kt` does no
  such check and no Kotlin file was touched by this branch — the claim was never true. Scoped to
  llama-cpp only.
- The runtime-resolution bug family (open item 4 above) had a fifth, final instance:
  `describeLoadError`/`toReadableStreamError`'s `UNSUPPORTED_PLATFORM` error text still read the
  parent entry's `.runtime` instead of the slot's. Closing it needed a control-flow change, not the
  simple field swap used for the other four instances — `ensureModelLoaded` rejects on exactly the
  path that needs the slot's runtime, so a return value never arrives; resolved with a synchronous
  `onSlotResolved` callback fired before the cache-hit early return, so both the success and error
  paths get it right.

### Verified by Task 6, on real GGUFs (host — no emulator available)

The Step 8 gate could not be run on device (the environment has no KVM and no display server), so
its four criteria were driven on the host through the production engine against the two pinned test
models. Results are tabulated in Step 8 below. In short: (1)(2)(3) pass, (4) passes on SmolLM2 and
is a documented FAIL on Qwen3.5 for template reasons. 57 Rust tests green, `cargo check
--target aarch64-linux-android` clean.

**Two defects the review caught, both of which compiled and passed a green suite:**

1. **`WORD` grammar triggers were dropped**, so `grammar_lazy_patterns` got an empty pattern list
   and constrained decoding was a silent no-op for most tool-tuned families. The plan's own Task 6
   snippet was the source; it is corrected in Step 5 with a warning note.
2. **A double `sampler.accept()`** — `llama_sampler_sample` already accepts internally. Latent and
   harmless while the sampler chain was stateless; the moment the grammar actually armed it emptied
   the grammar stacks and llama.cpp `abort()`ed the process.

**Still open after Task 6:**

- **The on-device gate.** `npm run test:android` was never run for Task 6. So were not exercised:
  the Android IPC hop carrying `LlmEvent` to JS, `scripts/check-llama-shim-symbols.sh` against the
  four new shim entry points (a cdylib is not linked by `cargo check`), device performance/memory,
  and whether the decode's dedicated `std::thread` survives backgrounding under `AgentService.kt`.
- **`GGML_ASSERT(!stacks.empty())` is now on a live path.** Grammars actually engage as of the fix
  round, and that assert calls `abort()`, which no `catch_unwind` can intercept. Constrained
  sampling should make it unreachable and the one known route is fixed, but a process-level abort in
  a mobile app warrants exercising tool calls across several catalog models on device — and deciding
  whether `constrained_decoding` should default off until that has run.

### Task 5 review findings — landed in `377be95`

Task 5 reviewed **spec ✅ / quality approved**. A fix round was dispatched for the following and had
not landed when this was written — **check `git log` before assuming any of it is outstanding.**

**Important:**

- **Two workflows build cargo without the new prerequisites and will go red on merge.**
  `.github/workflows/build-apk.yml:62` (release/tag APK job) and `.github/workflows/android.yml:45`
  (nightly emulator job, which runs `test:android` at `:141`) install none of `cmake` /
  `ninja-build` / `libclang-dev`. Only `_fast-suite.yml`'s rust job and both `android-build.yml`
  jobs were patched. Same apt step needed in both. Relatedly, `android.yml`'s "Free disk space"
  step (`:24`) is now materially more load-bearing.
- **Nothing pins the release-before-load ordering** at `llama_cpp_engine.rs:108` — the one Critical
  invariant this task owns. Moving that call after the load, or deleting it, leaves all 15 tests
  green while silently reintroducing two-models-resident (an OOM kill on a phone). Coverage should
  go in the env-gated real-GGUF test: after a successful load, load again with a bogus path and
  assert both the error and `status().loaded == false`.

**Minor:** `ninja-build` is inert as installed — nothing sets `CMAKE_GENERATOR`, so CMake uses Unix
Makefiles and the "halves the cold CMake stage" comment is false; the env-gated test's skip uses
`eprintln!`, which `cargo test` captures, so the skip is invisible in CI; `llama/model.rs:43-49`
uses `Read::read`, so a short read on a valid GGUF is misreported as "bad magic" (`read_exact` plus
a distinct truncated-file error is better); `check-llama-shim-symbols.sh:6-11`'s comment overstates
its staleness guarantee; `threads_default_to_half_the_cores_and_never_zero` asserts only `>= 1`.

**Verified good, recorded so nobody re-checks:** the T5-A guard is real — every failure path
(nonexistent `.so`, no artifact, `PATH` stripped of `nm`/`llvm-nm`) exits 1, because "cannot find
the input" collapses to 0 defined and trips assertions 2 and 3; the Gradle `merged_native_libs`
path is confirmed green, not just a hand-built cdylib. A too-small `n_rs_seq` **cannot** corrupt
output — `llama-memory-recurrent.cpp:181-190` returns false *before* any mutation and
`llama-memory-hybrid.cpp:143-150` only touches the attention cache on success, so a rejected
rollback leaves both caches pristine. Same-runtime reload is memory-safe.

### Three landmines waiting specifically for Task 6

1. **`LlamaModel.model` is `pub(crate)` with no public raw accessor**
   (`llama-cpp-2-0.1.153/src/model.rs:30`), so `shim/chat_shim.h`'s planned
   `pidroid_chat_templates_init(const struct llama_model *, …)` cannot be fed from the facade
   directly. It is `#[repr(transparent)]` over `NonNull<llama_model>` and `llama_cpp_sys_2` is
   already a direct dependency, so a transmute works. The tempting fallback — passing
   `model = nullptr` plus a template string — **silently loses the model's bos/eos tokens** unless
   they are passed as overrides. This degrades quietly, which is what makes it dangerous.
2. **`n_rs_seq`'s safety depends on the caller honouring `seq_rm`'s `false` return.** Ignoring it
   and decoding from `keep` anyway produces wrong output, not merely slow output.
3. **Once `generate` clones the `Arc`s into a `spawn_blocking` task, `release()` becomes a refcount
   decrement** — a load issued mid-decode could transiently keep two models resident. Task 6 must
   cancel-and-join.

### Environment notes for whoever picks this up

- `npm install` first, then `npm run android:init` — `src-tauri/gen/` is git-ignored and must be
  regenerated per checkout/worktree. Never symlink it to another checkout's.
- Android builds need `source scripts/android-env.sh` **chained into the same shell command**;
  Bash tool calls do not persist shell state.
- **The 5 GGUF models are local-only** (~14.4 GB, cached outside the repo with a
  `gguf-manifest.json` sidecar). The model-catalog decision doc ends with a ready-to-run download
  table — repo, revision SHA, filename, size, sha256, and pinned `resolve` URLs. Re-fetch there.
- **Disk is a real constraint.** llama.cpp's CMake builds grew one worktree's `target/` from 5.7 GB
  to 17 GB and filled a 480 GB volume. Check `df -h` before starting, and prefer cleaning stale
  `src-tauri/target` directories in *other* worktrees over anything else.

## Global Constraints

- **Crate version — DECIDED by Task 4 (2026-08-01): pin both crates with `=` at `0.1.153` and carry our own `common_chat_*` C++ shim.** The shim was verified to compile, link **and run** against `libllama-common.a` from a downstream crate on host *and* `aarch64-linux-android`, in both a bin and a release cdylib. See [`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md) — §5.1 has the copy-pasteable `Cargo.toml`, and §7 has five binding implementation traps addressed to Tasks 5 and 6, four of which surface only on a device.
  - **`=0.1.146` was this plan's original default and is now REJECTED — do not re-litigate.** It was chosen because it is the newest release retaining the deleted tool-calling FFI (removed in `fed596a`, 2026-06-08). Two findings overturned it: (a) the shim links, so the FFI can be re-added in our own repo while tracking current llama.cpp; (b) 0.1.146 has no `n_rs_seq` recurrent-state rollback — `llama_memory_recurrent::seq_rm` returns `false` for *any* partial truncation — so that version can never roll back at all, at any setting, which permanently forecloses MTP/speculative decoding on both Qwen3.5 catalog entries. (Task 6 later measured that this does **not** deliver cross-turn KV-prefix reuse on 0.1.153 either — see §10 of the version-choice decision doc — but the version decision stands on independent grounds: 0.1.146 also lacks the tool-calling FFI, and upstream declined to restore it.) It is also a permanent dead end: the crate maintainers were asked to restore the API (PR #1048) and declined, so the pin could never be lifted by waiting.
  - **Still true and still required:** the facade declares the sys crate with a caret, so **the facade does not pin the sys crate**, and a skew is a hard compile error after ~3.5 min of wasted CMake. Pin both. Task 4 found a second independent reason: the shim's `build.rs` locates the vendored headers by a version-literal registry path.
- **Do not paste the spec's example HF repo names into the catalog.** They are second-hand and explicitly unverified — huggingface.co was blocked when the spec was written. **Task 1 locks the real list before anything else runs**, so that the multi-gigabyte downloads can start by hand and proceed in the background.
- **`ANDROID_MIN_SDK=28`** (`scripts/android-versions.env`) — already set on this branch; do not change.
- **Android build requires `source scripts/android-env.sh` first.** Bash tool calls do not persist shell state; chain it into every command that builds for Android.
- **v1 scope, do not exceed:** text-only (no `mtmd`), single-file quants only (no multi-part GGUF), no speculative decoding. *(Follow-up plan for lifting the last two of those: [`2026-08-02-local-llm-mtp-speculative-decoding.md`](2026-08-02-local-llm-mtp-speculative-decoding.md) — not started.)*
- **Never modify** `src/agent/local-llm/event-adapter.ts` or `src/agent/local-llm/request-mapping.ts`. If you believe you need to, the wire protocol has drifted from the spec — stop and escalate.
- **Existing catalog entries stay `runtime: "litert-lm"`.** This feature shipped dormant through
  Task 10; Task 11 added four NEW `llama-cpp` entries beside them without touching the four
  existing ones. The constraint remains "do not convert an existing entry", not "add none".
- **Every Rust change must pass** `cargo check --target aarch64-linux-android`, not just a host check — a host check skips all `#[cfg(target_os = "android")]` code.

## File Structure

**Created:**
- `docs/superpowers/decisions/<date>-llama-cpp-model-catalog.md` — Task 1's locked model list
- `src-tauri/plugins/tauri-plugin-local-llm/src/engine.rs` — the `LocalLlmEngine` trait both engines implement
- `src-tauri/plugins/tauri-plugin-local-llm/src/litertlm_engine.rs` — trait impl forwarding to the Kotlin plugin (Android only)
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/mod.rs` — backend singleton, error enum, re-exports
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/model.rs` — GGUF load, magic assertion
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs` — context + `cached_tokens`
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/generate.rs` — template, sampler, decode loop, cancellation
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/stream_decode.rs` — incremental UTF-8 + stop-sequence decoder
- `tests/local-llm-runtime-selection.test.ts` — catalog/path/orphan unit tests
- `tests/e2e/local-model-runtime-journey.spec.ts` — Settings→Chat journey
- `tests/android/local-llm-llama.spec.ts` — emulator spec

**Modified:**
- `src/local-llm/catalog.ts` — `LocalLlmRuntime`, `runtime` field, runtime-aware `modelRelativePath`
- `src/local-llm/orphan-sweep.ts` — accept both artifact filenames
- `src-tauri/plugins/tauri-plugin-local-llm/src/models.rs` — `runtime`/`context_size` on load, `runtime` on status
- `src-tauri/plugins/tauri-plugin-local-llm/src/{lib,mobile,desktop}.rs` — engine dispatch
- `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts` — guest types
- `src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml` — pinned deps
- `src/extensions-default/local-model-provider.ts` — runtime in load call + `loadedModelKey`
- `scripts/pin-local-models.mjs` — GGUF sibling selection
- `scripts/setup-android-env.sh` — install cmake + libclang
- `.github/workflows/android-build.yml` — source `android-env.sh` in the APK job
- `src/ui/LocalModelSection.tsx` — runtime badge
- `docs/architecture/local-llm.md` — two-runtime restructure

---

### Task 1: Research and lock the model catalog

**First, deliberately.** This task needs network access to huggingface.co and produces **no code** —
its deliverable is a decision document naming exact repos, revisions, filenames, sizes and hashes.
It is first so the model list is locked before anything depends on it, and so the multi-gigabyte
downloads can be started by hand and run in the background while Tasks 2–10 proceed.

**Why a document and not catalog entries:** the `runtime` field these entries need does not exist
until Task 2. Writing `AUTHORED_MODELS` here would not compile. Task 2 adds the field, Task 8 pins
the network-derived values from this document — so the *decision* lands now and the *code* lands
when there is somewhere to put it.

Everything about specific HF repos in the spec is second-hand: huggingface.co was blocked from every
environment used to write it, so no repo listing, file size, or quant name was ever confirmed. **Do
not copy the spec's example repo names.** Verify each one.

**Files:**
- Create: `docs/superpowers/decisions/<date>-llama-cpp-model-catalog.md`

**Interfaces:**
- Consumes: nothing (first task)
- Produces: for each chosen model — `id`, `hfRepo`, `revision` (SHA), `fileName`, `sizeBytes`,
  `sha256`, `quant`, `contextWindow`, `toolCalling`, `thinking`. Tasks 2 and 8 consume these.

- [x] **Step 1: Target parity with the LiteRT-LM catalog**

Today's entries are `qwen3-0.6b`, `qwen3-8b`, `gemma-4-e2b-it`, `gemma-4-e4b-it`. Produce GGUF
candidates covering the same ground:

- **One small and one larger Qwen**, at sizes comparable to 0.6B and 8B — but on **Qwen3.5 or
  Qwen3.6**, not Qwen3.
- **Gemma 4 E2B and E4B.**

**Architecture check before choosing.** Our vendored llama.cpp has `LLM_ARCH_QWEN35`, so a Qwen3.5
model loads. If you pick a **3.6**, first confirm its architecture is present in the vendored
`src/llama-arch.cpp` for whichever crate version Task 4 selects — a GGUF whose architecture is
unknown to the build simply will not load, and this is cheap to check and expensive to discover
later. If 3.6 is absent, fall back to 3.5 and note it.

- [x] **Step 2: Verify each candidate, first-hand**

For every entry record, with a URL you actually opened:

- exact repo, **revision SHA** (never a branch), filename, size in bytes, sha256
- quant (**Q4_K_M is the floor** — below it, small models emit malformed tool calls)
- confirmation it is a **single file** (reject multi-part `-00001-of-000N.gguf` for v1)
- context window, and whether the template supports tools and thinking

Prefer models with a fixture in llama.cpp's `tests/test-chat.cpp` — that makes their tool-call
parsing regression-tested upstream. Publisher order: `unsloth`, then `bartowski`, then the vendor's
own QAT GGUF.

**Two `.gguf` files in a repo are not the weights**: `mmproj-*.gguf` (vision projector) and
`mtp-*.gguf` (speculative-decoding drafter). Neither is a shard; neither is what we want.

- [x] **Step 3: Check for a QAT GGUF of Gemma 4**

Google reportedly publishes `google/gemma-4-E{2,4}B-it-qat-q4_0-gguf` — QAT training exported to
Q4_0 GGUF. If it exists, evaluate against the unsloth/bartowski quants and prefer it if quality
holds, since it ships the vendor's own template.

Sizing check while there: Gemma 4's "E2B" is 2.3B *effective* of 5B total (Per-Layer Embeddings), so
the GGUF carries full PLE tables. Record the **real** file size and budget RAM against it, not
against "2B".

- [x] **Step 4: Resolve the wNa8o8 question — check the CONTAINER, not the name**

`wNa8o8` is a **quantization recipe** (N-bit weights, 8-bit activations/outputs), not a container
format — it may appear only in a model card or config. So "is it wNa8o8" is the wrong question. Ask:

1. **What container is it published in?** `.litertlm` vs compressed-tensors/safetensors. Google's
   `-qat-mobile-ct` naming suggests compressed-tensors for at least one variant.
2. **Is there a pre-converted QAT GGUF** of the same base model?

Route the outcome:

- **`.litertlm` container** → propose it as a **`runtime: "litert-lm"` entry** in the findings doc.
  Not a llama.cpp entry, but a mobile-QAT Gemma 4 is exactly what that engine exists for, so this is
  an opportunity, not a dead end. Do not discard it and do not mis-file it here.
- **Convertible checkpoint** → note that GGUF quantization is **weight-only**; there is no static
  activation quantization in GGUF, so the `a8o8` half cannot survive conversion. Prefer a
  **pre-converted** QAT GGUF over rolling our own — naively converted QAT checkpoints are reported to
  underperform plain PTQ.

Record what you found, including the container, rather than reasoning from the name.

- [x] **Step 5: Pick the emulator test model too**

Task 10 needs a small GGUF for the Android suite. Confirm a **SmolLM2-135M-Instruct** GGUF
(~140 MB at Q8_0) and record its repo/revision/filename in the same document, so Task 10 has it
ready. It converts as the ordinary `llama` architecture, so support is not in question.

- [x] **Step 6: Write the decision document**

Record: what you chose, what you rejected and why, **every URL you opened**, and any spec claim your
findings contradict — the spec's "Which models, and from where" section is explicitly marked
unverified and should be corrected from this task's results.

End the document with a **ready-to-run download list** (repo, revision, filename, size, sha256) so
the large artifacts can be fetched by hand immediately, in parallel with the rest of the plan.

- [x] **Step 7: Commit**

```bash
git add docs/superpowers/decisions/
git commit -m "docs(local-llm): lock the GGUF model catalog"
```

**Then start the downloads** before moving on to Task 2 — they are the long pole and nothing else in
the plan blocks on them.

---

### Task 2: Runtime dimension in the catalog

Pure TypeScript data layer. No Rust, no UI. Everything downstream depends on these names.

**Files:**
- Modify: `src/local-llm/catalog.ts`
- Modify: `src/local-llm/orphan-sweep.ts`
- Test: `tests/local-llm-runtime-selection.test.ts` (create)

**Interfaces:**
- Consumes: nothing (first task)
- Produces:
  - `export type LocalLlmRuntime = "litert-lm" | "llama-cpp"`
  - `LocalModelEntry.runtime: LocalLlmRuntime` (also on `AuthoredModelEntry`, `LocalModelVariant`)
  - `export function artifactFileName(runtime: LocalLlmRuntime): string` → `"model.litertlm"` | `"model.gguf"`
  - `modelRelativePath(entry: LocalModelEntry, soc: string): string` — signature unchanged, reads `entry.runtime` internally

- [x] **Step 1: Write the failing test**

Create `tests/local-llm-runtime-selection.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import {
  LOCAL_MODEL_CATALOG,
  artifactFileName,
  modelRelativePath,
  type LocalModelEntry,
} from "../src/local-llm/catalog";

function entry(over: Partial<LocalModelEntry> = {}): LocalModelEntry {
  return {
    id: "test-model", name: "Test", hfRepo: "acme/test", runtime: "litert-lm",
    url: null, fileName: null, sizeBytes: null, sha256: null, pinned: false,
    requiresHfToken: false, toolCalling: true, thinking: false,
    backends: ["cpu"], contextWindow: 4096, ...over,
  };
}

describe("artifact filename is runtime-derived", () => {
  it("maps each runtime to its artifact filename", () => {
    expect(artifactFileName("litert-lm")).toBe("model.litertlm");
    expect(artifactFileName("llama-cpp")).toBe("model.gguf");
  });

  it("builds a .litertlm path for a litert-lm entry", () => {
    expect(modelRelativePath(entry({ runtime: "litert-lm" }), "portable")).toBe(
      "models/test-model/portable/model.litertlm",
    );
  });

  it("builds a .gguf path for a llama-cpp entry", () => {
    expect(modelRelativePath(entry({ runtime: "llama-cpp" }), "portable")).toBe(
      "models/test-model/portable/model.gguf",
    );
  });

  it("keeps the soc slot segment so variants still coexist", () => {
    expect(modelRelativePath(entry({ runtime: "llama-cpp" }), "qualcomm-sm8750")).toBe(
      "models/test-model/qualcomm-sm8750/model.gguf",
    );
  });

  it("ships every existing catalog entry as litert-lm", () => {
    expect(LOCAL_MODEL_CATALOG.length).toBeGreaterThan(0);
    for (const e of LOCAL_MODEL_CATALOG) {
      expect(e.runtime, `${e.id} must declare a runtime`).toBe("litert-lm");
    }
  });
});
```

- [x] **Step 2: Run test to verify it fails**

Run: `npx vitest run tests/local-llm-runtime-selection.test.ts`
Expected: FAIL — `artifactFileName` is not exported.

- [x] **Step 3: Implement in `src/local-llm/catalog.ts`**

Add the type and helper near `LocalLlmBackend` (around line 33):

```ts
/** Which on-device engine executes a given catalog entry's artifact.
 *
 * This is a catalog property, NOT a global setting and NOT sniffed from the
 * file: the runtime decides the artifact FILENAME, so it must be known before
 * the download exists. It also scopes the meaning of `backends`,
 * `contextWindow`, `thinking` and `toolCalling` — see
 * docs/superpowers/specs/2026-07-31-local-llm-llama-cpp-design.md
 * ("Why not a global setting"). */
export type LocalLlmRuntime = "litert-lm" | "llama-cpp";

/** Final path segment for a runtime's artifact. The engine additionally
 * asserts the file's magic bytes match the declared runtime at load time, so a
 * mis-authored entry fails loudly rather than confusingly downstream. */
export function artifactFileName(runtime: LocalLlmRuntime): string {
  return runtime === "llama-cpp" ? "model.gguf" : "model.litertlm";
}
```

Add `runtime: LocalLlmRuntime;` to `AuthoredModelEntry`, to `LocalModelVariant`, and to
`LocalModelEntry` (with a doc comment pointing at `LocalLlmRuntime`). Add
`runtime: "litert-lm",` to all four `AUTHORED_MODELS` entries and all three
`E2E_TEST_AUTHORED_MODELS` entries. Then change the last line of `modelRelativePath`:

```ts
export function modelRelativePath(entry: LocalModelEntry, soc: string): string {
  return `models/${entry.id}/${sanitizeSocSegment(soc)}/${artifactFileName(entry.runtime)}`;
}
```

- [x] **Step 4: Run test to verify it passes**

Run: `npx vitest run tests/local-llm-runtime-selection.test.ts`
Expected: PASS (5 tests)

- [x] **Step 5: Make the orphan sweep runtime-aware**

`src/local-llm/orphan-sweep.ts`'s `parseModelSlotPath` hardcodes `parts[3] !== "model.litertlm"`
(`:32`), so every `.gguf` download would be classified as an orphan and deleted on next mount. It must
accept either filename *and* check the filename matches the entry's declared runtime — otherwise a
stale `.litertlm` left behind when an entry switches runtime would never be swept.

Add to `tests/local-llm-runtime-selection.test.ts`:

```ts
import { findOrphanedDownloads } from "../src/local-llm/orphan-sweep";
import type { DownloadEntry } from "@pidroid/plugin-file-downloader";

const ROOT = "/downloads";
const row = (downloadId: number, absolutePath: string) =>
  ({ downloadId, absolutePath, status: "complete" }) as unknown as DownloadEntry;

describe("orphan sweep is runtime-aware", () => {
  const catalog = [
    entry({ id: "gguf-model", runtime: "llama-cpp", pinned: true }),
    entry({ id: "litert-model", runtime: "litert-lm", pinned: true }),
  ];

  it("keeps a .gguf slot belonging to a llama-cpp entry", () => {
    expect(
      findOrphanedDownloads([row(1, `${ROOT}/models/gguf-model/portable/model.gguf`)], ROOT, catalog),
    ).toEqual([]);
  });

  it("keeps a .litertlm slot belonging to a litert-lm entry", () => {
    expect(
      findOrphanedDownloads([row(2, `${ROOT}/models/litert-model/portable/model.litertlm`)], ROOT, catalog),
    ).toEqual([]);
  });

  it("orphans an artifact whose filename contradicts the entry's runtime", () => {
    // Entry switched to llama-cpp; the old .litertlm can never be selected again.
    expect(
      findOrphanedDownloads([row(3, `${ROOT}/models/gguf-model/portable/model.litertlm`)], ROOT, catalog),
    ).toHaveLength(1);
  });

  it("still orphans a path whose id is not in the catalog", () => {
    expect(
      findOrphanedDownloads([row(4, `${ROOT}/models/removed/portable/model.gguf`)], ROOT, catalog),
    ).toHaveLength(1);
  });
});
```

Implement by having `parseModelSlotPath` return `{ id, soc, fileName }`, accepting `parts[3]` when it
is either artifact filename, and adding the runtime check to `findOrphanedDownloads`:

```ts
const expected = artifactFileName(catalog.find((e) => e.id === id)!.runtime);
if (!isKnownCatalogSlot(id, soc, catalog) || fileName !== expected) {
  orphans.push({ downloadId: row.downloadId, id, soc });
}
```

Guard the `.find()!` — reorder so `isKnownCatalogSlot` (which already handles a missing entry) is
evaluated first and short-circuits.

- [x] **Step 6: Run the full unit suite**

Run: `npm test`
Expected: PASS. `npm run build` must also pass — `runtime` is a required field, so every construction
site of these types is a compile error until updated. Fix each one.

- [x] **Step 7: Commit**

```bash
git add src/local-llm/catalog.ts src/local-llm/orphan-sweep.ts tests/local-llm-runtime-selection.test.ts
git commit -m "feat(local-llm): make the engine runtime a catalog property"
```

---

### Task 3: Wire protocol and engine dispatch scaffolding

Rust plumbing only. The llama.cpp arm returns a clear "not implemented" — the suite stays green and
the LiteRT-LM path is provably untouched.

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/models.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/mobile.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/desktop.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts`

**Interfaces:**
- Consumes: `LocalLlmRuntime` string values `"litert-lm"` / `"llama-cpp"` from Task 2
- Produces:
  - Rust `enum Runtime { LitertLm, LlamaCpp }` with `Runtime::parse(&str) -> Result<Self>`
  - `LoadModelRequest.runtime: String`, `LoadModelRequest.context_size: Option<u32>`
  - `StatusResponse.runtime: Option<String>`
  - guest-js `loadModel({ runtime, contextSize, ... })`

- [x] **Step 1: Add the wire fields in `models.rs`**

In `LoadModelRequest`:

```rust
    /// Which on-device engine runs this artifact: "litert-lm" | "llama-cpp".
    /// Authored per catalog entry (see src/local-llm/catalog.ts) — never
    /// sniffed and never a global preference, because it decides the artifact
    /// filename and therefore has to be known before the download exists.
    pub runtime: String,
    /// Requested KV-cache size in tokens. Meaningful only for "llama-cpp",
    /// where n_ctx is a load parameter; a LiteRT-LM artifact bakes its
    /// cache_length in at conversion time and ignores this.
    pub context_size: Option<u32>,
```

In `StatusResponse`:

```rust
    /// Which engine currently holds the loaded model, if any. Absent when
    /// nothing is loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
```

- [x] **Step 2: Add the `Runtime` enum in `models.rs`**

```rust
/// The engine selector carried by `LoadModelRequest.runtime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    LitertLm,
    LlamaCpp,
}

impl Runtime {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "litert-lm" => Ok(Self::LitertLm),
            "llama-cpp" => Ok(Self::LlamaCpp),
            other => Err(format!(
                "unknown runtime {other:?} (expected \"litert-lm\" or \"llama-cpp\")"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LitertLm => "litert-lm",
            Self::LlamaCpp => "llama-cpp",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Runtime;

    #[test]
    fn parses_known_runtimes_and_rejects_others() {
        assert_eq!(Runtime::parse("litert-lm"), Ok(Runtime::LitertLm));
        assert_eq!(Runtime::parse("llama-cpp"), Ok(Runtime::LlamaCpp));
        assert!(Runtime::parse("gguf").is_err());
        assert!(Runtime::parse("").is_err());
    }

    #[test]
    fn as_str_round_trips_through_parse() {
        for r in [Runtime::LitertLm, Runtime::LlamaCpp] {
            assert_eq!(Runtime::parse(r.as_str()), Ok(r));
        }
    }
}
```

- [x] **Step 3: Run the Rust tests**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm`
Expected: PASS (2 tests)

- [x] **Step 4: Extract the `LocalLlmEngine` trait**

Create `src/engine.rs`. This is the seam both engines implement, so the dispatch below is one code
path rather than a `match` repeated at every command:

```rust
use tauri::ipc::Channel;
use crate::models::{LlmEvent, LoadModelRequest, LoadModelResponse, LocalLlmRequest, Runtime, StatusResponse};
use crate::Result;

/// The contract every on-device engine satisfies.
///
/// Implemented by `LiteRtLmEngine` (a thin forwarder to the Kotlin plugin,
/// Android only) and `LlamaCppEngine` (Rust-native, every platform). The trait
/// lives here rather than being implied by a match in mobile.rs so the
/// one-engine-at-a-time invariant has exactly one enforcement point: the
/// `Option<Box<dyn LocalLlmEngine>>` in plugin state.
pub trait LocalLlmEngine: Send + Sync {
    fn load(&mut self, req: &LoadModelRequest) -> Result<LoadModelResponse>;
    fn generate(&self, req: &LocalLlmRequest, on_event: Channel<LlmEvent>) -> Result<()>;
    fn cancel_generation(&self, request_id: &str) -> Result<()>;
    fn unload(&mut self) -> Result<()>;
    fn status(&self) -> Result<StatusResponse>;

    /// Which runtime this engine is, for `status()` and the swap check.
    fn runtime(&self) -> Runtime;

    /// LiteRT-LM-only introspection. Defaulted rather than mandatory: llama.cpp
    /// at the pinned version has no MTP support to report on, and forcing every
    /// engine to answer would push a LiteRT-LM-shaped question into an engine
    /// with no opinion on it.
    fn supports_speculative_decoding(&self) -> Option<bool> { None }
}
```

Create `src/litertlm_engine.rs` (`#[cfg(mobile)]`) holding a `LiteRtLmEngine` struct whose methods
are the `run_mobile_plugin` forwards currently inlined in `mobile.rs`. **The Kotlin side does not
change at all** — this is a pure move. `runtime()` returns `Runtime::LitertLm`;
`supports_speculative_decoding` returns what the Kotlin `status`/`load` response already carries.

- [x] **Step 5: Route every command through the resident engine**

Plugin state becomes `Mutex<Option<Box<dyn LocalLlmEngine>>>`. `load_model` parses
`payload.runtime` first (rejecting an unknown value before doing any work), then:

```rust
// One engine at a time, across BOTH runtimes. This is a memory constraint, not
// tidiness: each engine holds multi-gigabyte weights and loading a second
// before releasing the first is an OOM kill on a phone. Dropping the resident
// engine BEFORE constructing the new one is the whole invariant, and it lives
// here and nowhere else. It is also the concrete reason llama.cpp is in THIS
// plugin rather than a second one — two plugins would mean two independent
// locks and no shared view of what is resident.
let mut slot = self.engine.lock();
if slot.as_ref().map(|e| e.runtime()) != Some(requested) {
    if let Some(mut old) = slot.take() { let _ = old.unload(); }
    *slot = Some(new_engine(requested)?);
}
slot.as_mut().expect("just populated").load(&payload)
```

`new_engine(runtime)` is the platform-dependent factory: on mobile it can build either; on desktop
`Runtime::LitertLm` returns `UNSUPPORTED_PLATFORM` (there is no Kotlin there) while
`Runtime::LlamaCpp` succeeds. Keep the trait itself platform-neutral — the asymmetry belongs in the
factory.

For now `new_engine` returns "llama-cpp runtime not yet implemented" for `Runtime::LlamaCpp`; Task 5
fills it in. `generate`, `cancel_generation`, `unload_model` and `status` delegate to the resident
engine or return a "no model loaded" error.

`get_device_soc` stays **outside** the trait — it answers a question about the device, not a loaded
engine, and must work with nothing loaded (the download UI calls it at boot).

- [x] **Step 6: Update `guest-js/index.ts`**

Add to `loadModel`'s parameter object and to the `status()` return type:

```ts
  /** Which on-device engine runs this artifact. Authored per catalog entry
   * (src/local-llm/catalog.ts), never sniffed — it decides the artifact
   * filename, so it is known before the file exists. */
  runtime: "litert-lm" | "llama-cpp";
  /** Requested KV-cache size in tokens. llama-cpp only; a LiteRT-LM artifact
   * bakes its cache_length in at conversion time. */
  contextSize?: number;
```

- [x] **Step 7: Verify both targets compile**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Expected: PASS both. A host-only check does not compile the `#[cfg(target_os = "android")]` arms.

- [x] **Step 8: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/
git commit -m "feat(local-llm): add runtime selector to the plugin wire protocol"
```

---

### Task 4: Decide the crate version — does our own shim link?

**A spike, not a feature.** Its output is a decision plus evidence, and it gates Task 5's
`Cargo.toml`. Do it before any engine code exists, so we are not committed to a frozen dependency by
default.

The problem: `llama-cpp-2` 0.1.146 is the newest release with the tool-calling API we need; upstream
deleted it in `fed596a`. But the C++ that does the work — `common/chat.cpp`,
`chat-auto-parser-*.cpp`, `chat-diff-analyzer.cpp` — is **still vendored and still compiled** in the
current 0.1.153, behind a `common` cargo feature that is on by default. Only the FFI wrapper is gone.

**The question:** can a downstream crate compile its own `extern "C"` shim over `common_chat_*` and
link it against `llama-cpp-sys-2`'s build? If yes, we take current llama.cpp plus a small shim we
own. If no, we pin 0.1.146 and accept a dead end.

**Option ranking, for when you write the decision:** shim > pin 0.1.146 > Rust-native. The
Rust-native option (render with `minijinja`, constrain with `llguidance`, parse ourselves) is real
but ranks last: constraint is the easy half, and it still leaves us needing each model family's
tool-call convention — exactly what llama.cpp's autoparser derives for free.

**Independently of the outcome, adopt `llguidance` for constrained decoding.** The
`llguidance_sampler` module exists in *both* 0.1.146 and 0.1.153 and enforces JSON Schema directly,
so a tool's parameter schema needs no grammar-conversion step. One caveat from its own docs: building
the `TokEnv` walks the entire vocabulary (hundreds of ms), so build it **once per model** and reuse
the `Arc`-backed handle — never per request or per grammar.

**Files:** throwaway. Work in a scratch directory or a branch you discard; commit only the findings
doc.

- [x] **Step 1: Minimal link test**

In a scratch crate depending on `llama-cpp-2 = "0.1.153"` (default features, so `common` is on), add
a `build.rs` using `cc` to compile a one-function C++ shim:

```cpp
// shim.cpp
#include "chat.h"
extern "C" int pidroid_chat_smoke() {
    // Any symbol from common/chat.cpp is enough to prove linkage.
    auto tmpls = common_chat_templates_init(nullptr, "chatml");
    return tmpls ? 1 : 0;
}
```

You will need the include path for `llama.cpp/common`. `llama-cpp-sys-2`'s build emits
`cargo:include=` / `DEP_LLAMA_CPP_*` metadata — inspect `OUT_DIR` and the emitted `cargo:` lines to
find it rather than hardcoding a path.

- [x] **Step 2: Build it, host target first**

Run: `cargo build`
Expected: links, or fails with `undefined reference to common_chat_templates_init`.

A link failure here is the whole answer for the host. If it links, continue.

- [x] **Step 3: Repeat for Android**

Run: `source scripts/android-env.sh && cargo build --target aarch64-linux-android`
Expected: same result. This matters independently — the Android build goes through
`cargo_mobile2` and a different C++ stdlib configuration, so a host success does not imply it.

- [x] **Step 4: If it links, size the real shim**

Sketch (do not fully implement) the shim surface the design actually needs, and record an estimate:

- `common_chat_templates_init` / `common_chat_templates_apply` — render with tools, return prompt +
  grammar + triggers + `chat_format`
- `common_chat_parse` (or the streaming diff equivalent) — output text to structured tool calls
- Enough of `common_chat_msg` / `common_chat_tool` to marshal across the boundary

The relevant prior art is the deleted `wrapper_oai.cpp` from `fed596a` — read it at that commit for
the shape, since it solved exactly this problem.

- [x] **Step 5: Record the decision**

Write `docs/superpowers/decisions/<date>-llama-cpp-version-choice.md` with the link-test output for
both targets, the decision, and the reasoning. Then set Task 5's `Cargo.toml` accordingly:

- **Shim links** → `llama-cpp-2 = "0.1.153"` (or current) + our shim. Update the Global Constraints
  pin note, and the spec's "Version pinning" section, to match. Speculative decoding becomes
  reachable later; note that but do not implement it.
- **Shim does not link** → pin `=0.1.146` as the plan currently specifies, and record the link
  failure so nobody re-litigates it.

Either way the engine code in Tasks 4–5 is unchanged; only how it obtains template/parse differs.

---

### Task 5: llama.cpp dependency, toolchain, and model loading

First task that actually compiles llama.cpp. Read the spike doc's §2 and §6 before starting.

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml`
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/mod.rs`
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/model.rs`
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/context.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/{lib,mobile,desktop}.rs`
- Modify: `scripts/setup-android-env.sh`
- Modify: `.github/workflows/android-build.yml`

**Interfaces:**
- Consumes: `Runtime` from Task 3
- Produces:
  - `llama::Error` (variants `Cancelled`, `Panicked`, `InvalidInput(String)`, `NotFound{what,path}`, `Unsupported(&'static str)`, `PromptTooLong{tokens,context_size}`, `Llama{op,message}`)
  - `llama::Model::load(ModelLoadParams) -> Result<ModelRef, Error>`, `ModelRef = Arc<Model>`
  - `llama::Context::new(&ModelRef, ContextParams) -> Result<ContextRef, Error>`, `ContextRef = Arc<Context>`
  - `llama::Context::with_context_and_cache_mut(...)` — used by Task 6

- [x] **Step 1: Add pinned dependencies**

In `src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml`:

```toml
# llama.cpp engine. Pinned at 0.1.153 (current as of 2026-08-01) — the FIRST
# release we can use, not the last: 0.1.146 is a dead end.
#
# The OpenAI-compat tool-calling FFI was deleted in fed596a (2026-06-08,
# PR #1037), so this crate cannot pass tools into a chat template or parse tool
# calls back out. We supply that ourselves: `shim/chat_shim.cpp` compiles against
# llama.cpp's own `common/chat.h` and links `common_chat_*` out of
# libllama-common.a, which the `common` feature (default, both crates) still
# builds. Verified to link and run on host AND aarch64-linux-android — see
# docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md §2.
#
# Do NOT "fix" this by pinning 0.1.146 to get the old API back. 0.1.146 lacks
# `n_rs_seq` / recurrent-state rollback, which makes KV-prefix reuse across turns
# IMPOSSIBLE for Qwen3.5 (llama_memory_recurrent::seq_rm returns false for any
# partial truncation) — and two of our five catalog models are Qwen3.5. See §3.
# Upstream declined to restore the API (PR #1048, closed unmerged), so the pin
# could never be lifted by waiting.
#
# BOTH pinned with `=`: llama-cpp-2 declares llama-cpp-sys-2 with a caret, so a
# skew resolves sys 0.1.153 against an older facade — 22 compile errors, after
# ~3.5 min of wasted CMake, because the sys crate builds before the facade fails.
# See docs/superpowers/decisions/2026-07-31-llama-cpp-android-build-spike.md §6.
# The `=` pin is doubly load-bearing here: build.rs locates the vendored headers
# by a version-literal path under $CARGO_HOME/registry/src.
#
# Default features (`openmp`, `android-shared-stdcxx`, `common`) are correct on
# Android: build.rs skips openmp there, `common` is what compiles chat.cpp and the
# PEG autoparser, and android-shared-stdcxx makes CMake use ANDROID_STL=c++_shared
# and emit `cargo:rustc-link-lib=c++_shared` — which is in turn what makes
# cargo_mobile2 auto-package libc++_shared.so into jniLibs.
[target.'cfg(any(target_os = "android", target_os = "linux", target_os = "macos", target_os = "windows"))'.dependencies]
llama-cpp-2 = "=0.1.153"
llama-cpp-sys-2 = "=0.1.153"
self_cell = "1"

[target.'cfg(any(target_os = "android", target_os = "linux", target_os = "macos", target_os = "windows"))'.build-dependencies]
cc = "1"
```

The `cfg(any(...))` scoping — i.e. everywhere we ship — is deliberate. Do not put these in the bare
`[dependencies]` table without thought: a host `cargo check` will then trigger a host CMake build.

The `build.rs` that compiles the shim needs the vendored headers, and **`llama-cpp-sys-2` does not
emit an include path** — see decision §5.2 for the registry-glob sketch and §7 trap T5-B for why
this binds the `=` pin.

- [x] **Step 2: Verify the dependency resolves and builds for Android**

Run: `cd src-tauri && source ../scripts/android-env.sh && time cargo check --target aarch64-linux-android`
Expected: PASS. Budget ~2.5 min for the cold CMake stage (48–54 s measured on 24 cores). If it
panics with `Android NDK not found`, `ANDROID_NDK_ROOT` is not exported — re-source
`scripts/android-env.sh`.

There is no `cargo update -p llama-cpp-sys-2 --precise …` step any more: both crates are `=`-pinned
in `Cargo.toml` directly, which is what Task 4 concluded should have been done from the start.

- [x] **Step 3: Write the failing test for the GGUF magic assertion**

In `src/llama/model.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::has_gguf_magic;

    #[test]
    fn accepts_a_gguf_header() {
        assert!(has_gguf_magic(b"GGUF\x03\x00\x00\x00"));
    }

    #[test]
    fn rejects_a_non_gguf_header() {
        assert!(!has_gguf_magic(b"\x00asm\x01\x00\x00\x00"));
        assert!(!has_gguf_magic(b"GGU"));
        assert!(!has_gguf_magic(b""));
    }
}
```

- [x] **Step 4: Run it to verify it fails**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm has_gguf`
Expected: FAIL — `has_gguf_magic` not found.

- [x] **Step 5: Implement `llama/mod.rs`, `llama/model.rs`, `llama/context.rs`**

`mod.rs` — backend singleton and errors:

```rust
mod context;
mod model;

pub use context::*;
pub use model::*;

use llama_cpp_2::llama_backend::LlamaBackend;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Generation cancelled")]
    Cancelled,
    #[error("Generation panicked")]
    Panicked,
    #[error("{0}")]
    InvalidInput(String),
    #[error("{what} not found at {path}")]
    NotFound { what: &'static str, path: String },
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("Prompt length {tokens} exceeds context size {context_size}")]
    PromptTooLong { tokens: usize, context_size: u32 },
    #[error("{op}: {message}")]
    Llama { op: &'static str, message: String },
}

/// Process-global, initialised once. llama.cpp's backend is not per-model.
static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();

/// Poisoning is not a correctness signal here — a panic during generation is
/// already handled by catch_unwind, which invalidates the token cache. Taking
/// the inner guard keeps one panicked turn from bricking the engine.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn backend() -> Result<&'static LlamaBackend, Error> {
    match BACKEND.get_or_init(|| LlamaBackend::init().map_err(|e| e.to_string())) {
        Ok(b) => Ok(b),
        Err(message) => Err(Error::Llama { op: "Failed to initialize backend", message: message.clone() }),
    }
}
```

`model.rs` — load plus the magic assertion:

```rust
use llama_cpp_2::model::LlamaModel;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use super::{backend, Error};

pub struct ModelLoadParams {
    pub model_path: String,
    pub n_gpu_layers: Option<u32>,
    pub use_mmap: Option<bool>,
    pub use_mlock: Option<bool>,
}

pub struct Model { model: LlamaModel }
pub type ModelRef = Arc<Model>;

/// GGUF files start with the four ASCII bytes "GGUF". Checked before handing
/// the path to llama.cpp so a catalog entry that declares the wrong runtime
/// fails with a clear message instead of an opaque loader error.
pub(crate) fn has_gguf_magic(header: &[u8]) -> bool {
    header.starts_with(b"GGUF")
}

impl Model {
    pub fn load(params: ModelLoadParams) -> Result<ModelRef, Error> {
        let path = Path::new(&params.model_path);
        if !path.exists() {
            return Err(Error::NotFound { what: "Model file", path: params.model_path.clone() });
        }

        let mut header = [0u8; 4];
        let read = std::fs::File::open(path)
            .and_then(|mut f| f.read(&mut header))
            .map_err(|e| Error::Llama { op: "Failed to read model header", message: e.to_string() })?;
        if !has_gguf_magic(&header[..read]) {
            return Err(Error::InvalidInput(format!(
                "{} is not a GGUF file (bad magic) — check the catalog entry's runtime",
                params.model_path
            )));
        }

        let backend = backend()?;
        let mut model_params = llama_cpp_2::model::params::LlamaModelParams::default();
        if let Some(n) = params.n_gpu_layers { model_params = model_params.with_n_gpu_layers(n); }
        if let Some(l) = params.use_mlock { model_params = model_params.with_use_mlock(l); }

        let model = LlamaModel::load_from_file(backend, path, &model_params)
            .map_err(|e| Error::Llama { op: "Failed to load model", message: e.to_string() })?;
        Ok(Arc::new(Model { model }))
    }

    pub(crate) fn model(&self) -> &LlamaModel { &self.model }
}
```

`context.rs` — the context plus the token cache Task 6 needs. `LlamaContext` borrows the model, so
`self_cell` is what lets an owning struct hold both:

```rust
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::token::LlamaToken;
use self_cell::self_cell;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use super::model::ModelRef;
use super::{backend, lock, Error};

pub struct ContextParams { pub context_size: Option<u32>, pub n_threads: Option<i32> }

self_cell!(
    struct ContextCell {
        owner: ModelRef,
        #[covariant]
        dependent: LlamaContext,
    }
);

struct ContextState { cell: ContextCell, cached_tokens: Vec<LlamaToken> }

pub struct Context { state: Mutex<ContextState> }
pub type ContextRef = Arc<Context>;

// LlamaContext is not auto-Send/Sync, but every access goes through the mutex
// above and the engine is used from exactly one spawn_blocking task at a time.
unsafe impl Send for Context {}
unsafe impl Sync for Context {}

impl Context {
    pub fn new(model: &ModelRef, params: ContextParams) -> Result<ContextRef, Error> {
        let mut cp = LlamaContextParams::default();
        if let Some(size) = params.context_size {
            let size = NonZeroU32::new(size)
                .ok_or_else(|| Error::InvalidInput("context_size must be > 0".into()))?;
            cp = cp.with_n_ctx(Some(size));
        }
        if let Some(t) = params.n_threads {
            if t <= 0 { return Err(Error::InvalidInput("n_threads must be > 0".into())); }
            cp = cp.with_n_threads(t).with_n_threads_batch(t);
        }
        let cell = ContextCell::try_new(Arc::clone(model), |m| {
            m.model().new_context(backend()?, cp)
                .map_err(|e| Error::Llama { op: "Failed to create context", message: e.to_string() })
        })?;
        Ok(Arc::new(Context { state: Mutex::new(ContextState { cell, cached_tokens: Vec::new() }) }))
    }

    pub(crate) fn with_context_and_cache_mut<R>(
        &self,
        f: impl for<'a, 'b> FnOnce(&'b mut LlamaContext<'a>, &'b mut Vec<LlamaToken>) -> R,
    ) -> R {
        let mut state = lock(&self.state);
        let ContextState { cell, cached_tokens } = &mut *state;
        cell.with_dependent_mut(|_owner, ctx| f(ctx, cached_tokens))
    }

    pub(crate) fn invalidate_cache(&self) { lock(&self.state).cached_tokens.clear(); }
}
```

Default `n_threads` to `max(1, available_parallelism() / 2)` at the call site — using every core
starves the UI thread on a phone.

- [x] **Step 6: Run the tests**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm`
Expected: PASS (magic tests + Task 3's Runtime tests)

- [x] **Step 7: Wire load/unload/status into dispatch**

In `mobile.rs` and `desktop.rs`, make the `Runtime::LlamaCpp` arm of `load_model` call
`llama::Model::load` then `llama::Context::new`, storing both in plugin state and recording the
runtime. `unload_model` drops them; `status` reports `runtime: Some("llama-cpp")`. `generate` still
returns "not yet implemented" — that is Task 6. Run every call on
`tauri::async_runtime::spawn_blocking` wrapped in `catch_unwind`: model load is multi-second and
CPU-bound.

In `desktop.rs`, the `Runtime::LitertLm` arm keeps returning `UNSUPPORTED_PLATFORM`; only the
llama.cpp arm works there.

- [x] **Step 8: Add cmake + libclang to the toolchain script**

`scripts/setup-android-env.sh` does not install them today. Add both to its apt step, with a comment:

```bash
# cmake and libclang are hard prerequisites of llama-cpp-sys-2: it compiles
# llama.cpp from source via CMake and generates bindings with bindgen 0.72.
# Neither is implied by the Android SDK/NDK install.
```

- [x] **Step 9: Make the CI APK job source `android-env.sh`**

`.github/workflows/android-build.yml`'s `Build debug APK` step currently relies on
`android-actions/setup-android` exporting `ANDROID_NDK_ROOT`. That is the same incidental dependency
we removed in `6f53008`. Change the step to `source scripts/android-env.sh && npm run test:android:build`
and note why in a comment.

- [x] **Step 10: Verify Android compiles and commit**

Run: `source scripts/android-env.sh && cd src-tauri && cargo check --target aarch64-linux-android`
Expected: PASS

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/ src-tauri/Cargo.lock scripts/setup-android-env.sh .github/workflows/android-build.yml
git commit -m "feat(local-llm): load GGUF models through llama.cpp in the plugin's Rust core"
```

---

### Task 6: Generation — templating, tool calls, and streaming

**This is the riskiest task in the plan.** Everything else is predictable plumbing; this is where the
assumption that llama.cpp's chat autoparser yields usable tool calls gets tested. Budget
accordingly, and do the on-device check in Step 8 before declaring it done.

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/stream_decode.rs`
- Create: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/generate.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/llama/mod.rs`
- Modify: `src-tauri/plugins/tauri-plugin-local-llm/src/mobile.rs`, `desktop.rs`
- **Grow (created by Task 5 — do not recreate or rewrite):**
  `shim/chat_shim.h`, `shim/chat_shim.cpp`, `src/llama/chat_shim.rs`. Added to this list as an
  outcome of Task 4: the shim did not exist when this plan was written, and Steps 5–6 now route the
  template/parse path through it. See Step 5 for what each file already provides.

**Interfaces:**
- Consumes: `Context::with_context_and_cache_mut`, `Error` (Task 5); `LlmEvent`, `LocalLlmRequest` (existing `models.rs`)
- Produces: `llama::generate(ctx: &ContextRef, request: &LocalLlmRequest, emit: impl FnMut(LlmEvent)) -> Result<(), Error>`; `llama::cancel(request_id: &str)`

- [ ] **Step 1: Write failing tests for the two pure helpers**

In `src/llama/stream_decode.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::{append_only_prefix_len, StreamDecoder};
    use llama_cpp_2::token::LlamaToken;

    fn toks(ids: &[i32]) -> Vec<LlamaToken> { ids.iter().copied().map(LlamaToken).collect() }

    #[test]
    fn reuses_only_strict_prefix_extensions() {
        assert_eq!(append_only_prefix_len(&[], &toks(&[1])), 0);
        assert_eq!(append_only_prefix_len(&toks(&[1, 2]), &toks(&[1, 2])), 0, "identical is not an extension");
        assert_eq!(append_only_prefix_len(&toks(&[1, 2, 3]), &toks(&[1, 2])), 0, "shorter prompt");
        assert_eq!(append_only_prefix_len(&toks(&[1, 2]), &toks(&[1, 3, 4])), 0, "diverged");
        assert_eq!(append_only_prefix_len(&toks(&[1, 2]), &toks(&[1, 2, 3])), 2, "extension reuses");
    }

    #[test]
    fn withholds_partial_utf8_until_complete() {
        let mut d = StreamDecoder::new(&[]);
        assert_eq!(d.push_bytes(&[0xF0, 0x9F]).text, None);
        assert_eq!(d.push_bytes(&[0x99, 0x82]).text.as_deref(), Some("🙂"));
    }

    #[test]
    fn detects_a_stop_sequence_split_across_pushes() {
        let mut d = StreamDecoder::new(&["<|end|>".to_string()]);
        assert_eq!(d.push_bytes(b"hi <|en").text.as_deref(), Some("hi "), "partial stop withheld");
        let step = d.push_bytes(b"d|> more");
        assert!(step.stop, "stop must fire once the sequence completes");
        assert_eq!(step.text, None, "nothing after the stop marker is emitted");
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm stream_decode`
Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `stream_decode.rs`**

`append_only_prefix_len` is exactly the six lines from the spec. `StreamDecoder` holds
`generated_text: String`, `pending_bytes: Vec<u8>`, `stop_sequences: Vec<String>`,
`max_stop_len: usize`, and returns `DecodeStep { text: Option<String>, stop: bool }`.

Two behaviours the tests above pin down, both load-bearing:

- **Partial UTF-8**: a multi-byte codepoint can straddle two tokens. Buffer invalid trailing bytes
  and release them once complete; only lossily convert on `flush()`.
- **Partial stop sequence**: search from `prev_len - max_stop_len` so a stop marker split across two
  pushes is still found, and withhold any text from the match onward. This mirrors the
  withhold-and-release contract `response-text-scanner.ts` already implements for the LiteRT-LM
  path — no output is dropped, only delayed.

- [ ] **Step 4: Run to verify the tests pass**

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm stream_decode`
Expected: PASS (3 tests)

- [ ] **Step 5: Implement `generate.rs` — prompt and grammar**

> **REWRITTEN as an outcome of Task 4 (2026-08-01).** This step and Step 6 were originally written
> against `llama-cpp-2` 0.1.146's OpenAI-compat API — `OpenAIChatTemplateParams`,
> `model.apply_chat_template_oaicompat(...)`, `applied.streaming_state_oaicompat()`. **None of those
> exist in 0.1.153**; they are exactly what `fed596a` deleted. We now pin `=0.1.153` and carry our
> own shim — see [`../decisions/2026-08-01-llama-cpp-version-choice.md`](../decisions/2026-08-01-llama-cpp-version-choice.md).
> **Only the call surface changed. The intent of both steps — render with tools, install a lazy
> grammar, stream deltas, map to `LlmEvent` — is unchanged and still exactly right.** Do not
> "restore" the old API by pinning 0.1.146: that would silently undo the version decision and break
> Qwen3.5 prefix reuse (Step 8 criterion 4). The original code blocks are preserved below each
> replacement as `<details>` so the mapping is auditable.

**Task 5 already landed the shim skeleton. Task 6 GROWS these three files — it does not create or
rewrite them:**

- `src-tauri/plugins/tauri-plugin-local-llm/shim/chat_shim.h` — the contract file. The full planned
  C surface (`pidroid_chat_templates_init` / `_free` / `_apply`, `pidroid_chat_parse`,
  `pidroid_chat_compute_diffs`) is already written out there as a comment block, taken from decision
  doc §5.3. Implement that surface; do not invent a different one.
- `src-tauri/plugins/tauri-plugin-local-llm/shim/chat_shim.cpp` — has the reusable
  `guarded(fn, on_error)` wrapper and `pidroid_chat_string_free`. **Every new entry point must go
  through `guarded`** (a C++ exception crossing `extern "C"` is UB, and llama.cpp's chat/jinja/PEG
  code throws freely) and must allocate `char **` out-params with `malloc`, because the ownership
  convention is already settled by `pidroid_chat_string_free`.
- `src-tauri/plugins/tauri-plugin-local-llm/src/llama/chat_shim.rs` — holds the `extern "C"` decls
  and the memoised `verify_linkage()`. Add the marshalling layer (`CString`/`CStr`, serde types for
  the inputs/result/msg/diff JSON, an RAII handle for `common_chat_templates`) here.

**Call-surface map — old API → what replaces it:**

| Deleted 0.1.146 call | Replacement |
|---|---|
| `OpenAIChatTemplateParams { … }` | a serde struct serialised to the `inputs_json` string |
| `model.apply_chat_template_oaicompat(&template, &params)` | `pidroid_chat_templates_init` once per model + `pidroid_chat_templates_apply` per turn, over `common_chat_templates_apply` |
| `applied.{prompt,grammar,grammar_lazy,grammar_triggers,additional_stops}` | fields of the result JSON that `_apply` returns (plus `chat_format`, `generation_prompt`, `parser`) |
| `applied.streaming_state_oaicompat().update(...)` | `pidroid_chat_parse` over `common_chat_parse` + `pidroid_chat_compute_diffs` over `common_chat_msg_diff::compute_diffs` |

Build the prompt through llama.cpp's own chat layer — via the shim — so per-family tool syntax stays
upstream's problem:

```rust
// Once per model, not per turn: templates_init parses the Jinja source.
// Hold the handle on the loaded-model state alongside the ContextRef.
let tmpls = chat_shim::TemplatesHandle::new(model, /*template_override=*/ None)?;

// One serde struct -> one JSON string. Mirrors common_chat_templates_inputs
// (chat.h:189): messages, tools, tool_choice, json_schema,
// add_generation_prompt, enable_thinking, chat_template_kwargs.
let inputs = ChatTemplateInputs {
    messages: oai_messages,                       // from request.messages
    tools: request.tools.clone(),                 // <-- the whole point: 0.1.153's
                                                  //     apply_chat_template has no
                                                  //     parameter tools could travel through
    add_generation_prompt: true,
    enable_thinking: request.enable_thinking.unwrap_or(true),
    ..Default::default()
};

// -> prompt, grammar, grammar_lazy, grammar_triggers, preserved_tokens,
//    additional_stops, chat_format, generation_prompt, parser
let applied: ChatTemplateResult = tmpls.apply(&inputs)
    .map_err(|e| Error::Llama { op: "Failed to apply chat template", message: e.to_string() })?;
```

**Keep `applied.parser`.** It is the PEG arena, serialised by `common_peg_arena::save()`, and Step 6
must feed it back in. See the landmine note there — this is the field whose loss degrades silently.

<details><summary>Original (0.1.146) block, superseded — kept for auditability</summary>

```rust
let template_text = model.chat_template(None).ok()
    .and_then(|t| t.to_string().ok())
    .unwrap_or_else(|| "chatml".to_string());
let template = LlamaChatTemplate::new(&template_text)
    .map_err(|e| Error::InvalidInput(format!("Invalid chat template: {e}")))?;

let messages_json = serde_json::to_string(&oai_messages)?;   // from request.messages
let tools_json = request.tools.as_ref().map(serde_json::to_string).transpose()?;
let kwargs = request.enable_thinking
    .map(|on| format!(r#"{{"enable_thinking":{on}}}"#));

let params = OpenAIChatTemplateParams {
    messages_json: &messages_json,
    tools_json: tools_json.as_deref(),
    tool_choice: None,
    json_schema: None,
    grammar: None,
    reasoning_format: None,
    chat_template_kwargs: kwargs.as_deref(),
    add_generation_prompt: true,
    use_jinja: true,
    parallel_tool_calls: false,
    enable_thinking: request.enable_thinking.unwrap_or(true),
    add_bos: false,
    add_eos: false,
    parse_tool_calls: true,     // <-- the whole point; the reference impl leaves this false
};
let applied = model.apply_chat_template_oaicompat(&template, &params)
    .map_err(|e| Error::Llama { op: "Failed to apply chat template", message: e.to_string() })?;
```

</details>

Install the grammar the template produced. `constrained_decoding` selects between honouring it and
ignoring it — `"auto"` (default) means "use it when the template produced one", matching the existing
field's documented semantics.

**Unchanged by Task 4:** the *samplers* were never part of the deleted API.
`LlamaSampler::grammar` / `grammar_lazy_patterns` are present in 0.1.153 exactly as before (the
underlying `llama_rs_sampler_init_grammar*` symbols are still in `wrapper_common.h`). Only the
*source* of `grammar` / `grammar_lazy` / `grammar_triggers` changed: they now come off the shim's
result JSON rather than off an `applied` value returned by the crate, so `trigger_type` is our own
deserialised enum mirroring `common_grammar_trigger`, not a crate type:

> **CORRECTED 2026-08-01 after Task 6's review.** The snippet below originally kept only
> `Pattern`/`PatternFull` as patterns and dropped `COMMON_GRAMMAR_TRIGGER_TYPE_WORD`. **Three of the
> four trigger types are pattern sources, not two** — upstream pushes `regex_escape(word)` into the
> same list (`common/sampling.cpp:212-215`). Qwen3.5-0.8B's *only* trigger is
> `{type: WORD, value: "<tool_call>\n"}`, so the shipped code installed `grammar_lazy_patterns`
> with **zero** patterns and zero tokens: the lazy grammar could never arm, and
> `constrained_decoding: "on"` was a silent no-op for most tool-tuned families (`chat.cpp` shows
> WORD is the sole trigger type for `[TOOL_CALLS]`, `<|tool_call>`, `<|tool_call_begin|>`, …).
> Nothing failed; llama.cpp just logged `Grammar still awaiting trigger` forever.
>
> `PatternFull` was also passed raw where upstream anchors it `^…$` (`sampling.cpp:222-233`),
> turning a full match into a substring match.
>
> **A second bug was hiding behind the first.** Arming the grammar for the first time made the
> process `abort()` at `GGML_ASSERT(!stacks.empty())`, because the decode loop called
> `sampler.accept(token)` after `sampler.sample(...)` — and `llama_sampler_sample` already calls
> `llama_sampler_accept` internally (`llama-sampler.cpp`). The double accept advanced the grammar
> twice per token. It was invisible while the chain was greedy/dist-only (stateless samplers), and
> would have corrupted a penalties sampler just as quietly. **Do not add an explicit `accept` after
> `sample`.**

```rust
// Three of four trigger types are patterns. Mirrors common/sampling.cpp:212-233.
fn grammar_triggers_to_sampler_inputs(
    triggers: &[GrammarTrigger],
) -> Result<(Vec<String>, Vec<LlamaToken>), Error> {
    let mut patterns = Vec::new();
    let mut tokens = Vec::new();
    for trigger in triggers {
        match GrammarTriggerType::from_raw(trigger.trigger_type) {
            // regex_escape, per common/common.cpp:502 — a literal word containing
            // any of .^$|()*+?[]{}\ must be escaped or the regex misbehaves.
            Some(GrammarTriggerType::Word) => patterns.push(regex_escape(&trigger.value)),
            Some(GrammarTriggerType::Pattern) => patterns.push(trigger.value.clone()),
            // "^…$": the WHOLE output so far must match, which regex_search only
            // expresses with explicit anchors.
            Some(GrammarTriggerType::PatternFull) => patterns.push(anchor_pattern(&trigger.value)),
            Some(GrammarTriggerType::Token) => tokens.push(LlamaToken(trigger.token)),
            // Upstream GGML_ASSERTs here. Skipping silently is the bug above.
            None => return Err(Error::InvalidInput(format!(
                "unknown grammar trigger type {}", trigger.trigger_type))),
        }
    }
    Ok((patterns, tokens))
}

if !applied.grammar.is_empty() && constrained_decoding_enabled {
    let (patterns, tokens) = grammar_triggers_to_sampler_inputs(&applied.grammar_triggers)?;
    samplers.push(if applied.grammar_lazy {
        // Lazy: the model writes prose freely and is constrained to valid
        // tool-call JSON only once a trigger fires. Eager-constraining a
        // whole turn would force a tool call on every reply.
        LlamaSampler::grammar_lazy_patterns(model, &applied.grammar, "root", &patterns, &tokens)
    } else {
        LlamaSampler::grammar(model, &applied.grammar, "root")
    }.map_err(|e| Error::InvalidInput(format!("Invalid grammar: {e}")))?);
}
```

Assert the mapping in a unit test — it is pure, needs no model, and an inert lazy grammar produces
no error of any kind. On device, `Grammar triggered on regex: '…'` (llama-grammar.cpp:1420) is the
only positive evidence that constrained decoding actually engaged.

- [ ] **Step 6: Implement the decode loop and the parser bridge**

> **REWRITTEN as an outcome of Task 4** — see the note on Step 5. The parser bridge below replaces
> `applied.streaming_state_oaicompat()`, which does not exist in 0.1.153.

**Do not block the caller.** `LocalLlm::generate` holds the RwLock **read** lock for the whole
`engine.generate()` call, and `std::sync::RwLock` on Linux is **writer-preferring**: a decode-long
hold lets one queued `load_model`/`unload_model` (a writer) park every subsequent
`cancel_generation` — itself only a reader — behind it, and the user's cancel button does nothing
until the generation finishes on its own. So `generate` must spawn the decode and stream through the
`Channel`, or clone an `Arc` handle and drop the read guard before decoding. The contract is written
on `LocalLlm` in `src-tauri/plugins/tauri-plugin-local-llm/src/engine.rs` ("Contract for engine
implementors: `generate` MUST return promptly"); Task 3 landed it, and it binds this step.

Tokenize `applied.prompt`, reuse the KV prefix via `append_only_prefix_len`, decode the remainder in
`n_batch` chunks, then loop: sample → accept → break on `is_eog_token` → detokenize →
`StreamDecoder::push_bytes` → feed the parser → decode the token → append to `cached_tokens`.

Stop sequences are `applied.additional_stops` plus anything in the request. Check the cancel flag
once per token. On decode error, `ctx.clear_kv_cache()` and clear `cached_tokens` — a partially
decoded cache must never be reused.

The parser bridge is where parsed messages become `LlmEvent`s. The streaming model is
**parse-then-diff** rather than a stateful `update()`: `common_chat_parse` is a pure function over
the full generated text so far, and deltas come from diffing consecutive parses.

```rust
// Per turn. `applied.parser` and `applied.chat_format` both come from Step 5's
// templates_apply result.
let mut prev_msg = ChatMsg::default();

// ... inside the decode loop, after StreamDecoder yields more text:
let msg = chat_shim::parse(
    &generated_so_far,
    /*is_partial=*/ true,
    applied.chat_format,
    /*parse_tool_calls=*/ true,
    applied.parser.as_deref(),          // <-- LANDMINE 2, see below. Not optional.
    applied.generation_prompt.as_deref(),
)?;
for delta in chat_shim::compute_diffs(&prev_msg, &msg)? {
    for event in chat_delta_to_events(&delta, request_id)? {
        emit(event);
    }
}
prev_msg = msg;

// Once more at the end with is_partial=false, so the parser can settle a
// trailing partial tool call.
```

**Two landmines, both of which fail silently rather than loudly** (decision doc §7 trap T5-D; also
restated in `shim/chat_shim.h` and at the call site in `shim/chat_shim.cpp`):

1. **`common_chat_msg_diff_to_json_oaicompat` is GONE from `common`** — it moved into llama.cpp's
   `server`, which is the very change that triggered the crate's removal of the API. There is no
   drop-in. `pidroid_chat_compute_diffs` must serialize `common_chat_msg_diff` itself: 4 fields
   (`chat.h:131`), ~25 lines of nlohmann. This is arguably an improvement — our wire type is
   `LlmEvent`, not an OpenAI SSE delta, so we are free to emit our own shape.
2. **`common_chat_parser_params(const common_chat_params &)` does not carry the PEG arena.** The
   converting constructor (`chat.h:239`) copies only `format` and `generation_prompt`; the arena is
   a separate `parser` field. It must be round-tripped as a string through
   `common_peg_arena::save()` / `::load()` (`peg-parser.h:331-332`) — exactly what the deleted
   `wrapper_oai.cpp:474` and `:556` did. **Skip it and every parse silently degrades to
   content-only: no exception, no error, just tool calls that never appear.** If Step 8's criterion
   (3) fails, check this *first*, before concluding the spec's tool-calling premise is wrong.

`chat_delta_to_events` maps `content` → `LlmEvent::TextDelta`, `reasoning_content` →
`LlmEvent::ThinkingDelta`, and each tool-call entry → `LlmEvent::ToolCall`. Write it as a pure
function over `&str` so it is unit-testable without an engine, and test it with captured delta JSON
for all three shapes plus an empty delta.

Emit `LlmEvent::Usage` then exactly one `LlmEvent::Done` — or one `LlmEvent::Error`. Every path must
emit exactly one terminal event; `local-model-provider.ts`'s settle-on-reject depends on it
(`local-model-provider.ts:426-435`).

<details><summary>Original (0.1.146) parser-bridge block, superseded — kept for auditability</summary>

```rust
let mut parse_state = applied.streaming_state_oaicompat()
    .map_err(|e| Error::Llama { op: "Failed to init chat parser", message: e.to_string() })?;

// `update` returns OpenAI-format delta JSON: {"content": ...},
// {"reasoning_content": ...}, {"tool_calls": [...]}. is_partial=true while the
// turn is still streaming; call once more with false at the end so the parser
// can settle a trailing partial tool call.
for delta_json in parse_state.update(&new_text, true)? {
    for event in oai_delta_to_events(&delta_json, request_id)? {
        emit(event);
    }
}
```

The stateful `ChatParseStateOaicompat` handled the diffing internally. Its replacement splits that
into an explicit parse + `compute_diffs` pair, which is why `prev_msg` is now the caller's to hold.

</details>

- [ ] **Step 7: Cancellation, then run the full Rust suite**

`JobId` counter plus `HashMap<JobId, Arc<AtomicBool>>` keyed by the request id, polled once per
token, with a `Drop` guard removing the entry. Wire `cancel_generation` to set the flag.

Run: `cd src-tauri && cargo test -p tauri-plugin-local-llm && source ../scripts/android-env.sh && cargo check --target aarch64-linux-android`
Expected: PASS both

- [ ] **Step 8: Verify on a real device — do not skip**

Everything above is unverified at runtime. Build and install, then check with a small GGUF
(SmolLM2-135M-Instruct Q8_0, ~140 MB, is a good first target; a tool-tuned model such as Qwen3-0.6B
is needed to exercise tool calls properly — SmolLM is not tool-tuned):

Run: `npm run test:android:build` then install, or `npm run tauri dev` on desktop.

Confirm four things and record the results in the task report: (1) text streams; (2) reasoning lands
in the thinking block, not the answer; (3) a tool call arrives as a structured `tool_call` event;
(4) a second turn in the same conversation reuses the KV prefix (log `keep` and check it is non-zero).

**Criterion (4) must be exercised on a Qwen3.5 entry** (`qwen3.5-0.8b` is the cheap one), not only
on the SmolLM test model — decision doc §7 trap T6-E. Prefix reuse behaves differently by
architecture: SmolLM2 is plain `llama` and the Gemma 4 entries are not hybrid-recurrent, so all
three would pass criterion (4) on a build where Qwen3.5 reuse is entirely broken.

**OUTCOME (Task 6, measured on the host with real GGUFs — read this before re-running the step):**

| criterion | result |
|---|---|
| (1) text streams | PASS (SmolLM2; >1 delta, `Usage`, exactly one terminal event) |
| (2) reasoning in the thinking block | PASS (Qwen3.5, both directions: on -> 696 chars thinking / no `<think>` in the answer; off -> 0 thinking, answer present) |
| (3) structured `tool_call` | PASS on both halves — structured `ToolCall` with valid `argsJson` and no leakage into the answer, **and** the lazy grammar arms and fires (`Grammar triggered on regex: '<tool_call>\n'`). The grammar half only started working after the WORD-trigger fix in Step 5; before it, the parse half passed while decoding was entirely unconstrained. |
| (4) second turn reuses the KV prefix | **PASS on SmolLM2 (`keep=49`), FAIL on Qwen3.5 (`keep=0`)** |

Criterion (4)'s Qwen3.5 result is a **template property, not a bug to fix here**. Qwen3.5's template
appends `<think>\n\n</think>\n\n` to the *generation prompt* and omits it when re-rendering that
turn as history, so turn 2 diverges from the cache by that block plus every generated token.
`append_only_prefix_len` correctly declines. It is captured as a characterization test
(`append_only_reuse_declines_a_qwen35_second_turn`) that asserts `keep == 0`; if it ever fails, that
is good news and the finding needs revisiting rather than the test.

**Log `llama_n_rs_seq(ctx)` next to `keep`** — still worth doing, and it is what produced the
finding. llama.cpp clamps the value to 0 for architectures that do not support rollback and says so
only at `LLAMA_LOG_DEBUG`, so without the log a clamp and a genuine "reuse doesn't work" are
indistinguishable. It was *not* clamped here (`llama_context: n_rs_seq = 2`,
`CPU RS buffer size = 57.80 MiB` = 3 x 19.27 MiB), which is what made the diagnosis conclusive.
`N_RS_SEQ` is **0** as of Task 6 fix round 2 — the append-only strategy never requests a rollback,
and the mechanism's real consumer is MTP. See §10 of the version-choice decision doc.

If (3) fails, check the PEG-arena round-trip in Step 6 (landmine 2) **first** — a missing
`common_peg_arena::load()` makes every parse return content-only with no error of any kind. Only if
that is correct and (3) still fails, stop and escalate: the spec's tool-calling premise is wrong and
the design needs revisiting, not a workaround.

- [ ] **Step 9: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-local-llm/
git commit -m "feat(local-llm): stream llama.cpp generations with tool calls and reasoning"
```

---

### Task 7: Provider wiring

**Files:**
- Modify: `src/extensions-default/local-model-provider.ts`
- Test: `tests/local-model-provider.test.ts` (extend)

**Interfaces:**
- Consumes: `entry.runtime` (Task 2); `load_model`'s `runtime`/`contextSize` (Task 3)
- Produces: no new exports; `loadedModelKey` format becomes `"<id>:<soc>:<runtime>"`

- [ ] **Step 1: Write the failing tests**

`tests/local-model-provider.test.ts` builds its catalog fixtures inside `vi.hoisted()` (because
`vi.mock` factories hoist above module-scope consts) and partially mocks `src/local-llm/catalog`,
keeping every export real except `LOCAL_MODEL_CATALOG`. Add a GGUF fixture to that same
`vi.hoisted()` block:

```ts
  const pinnedGguf: LocalModelEntry = {
    id: "fixture-gguf",
    name: "Fixture GGUF Model",
    hfRepo: "acme/Fixture-GGUF",
    runtime: "llama-cpp",
    url: "https://huggingface.co/acme/Fixture-GGUF/resolve/main/fixture-Q4_K_M.gguf",
    fileName: "fixture-Q4_K_M.gguf",
    sizeBytes: 222222,
    sha256: "c".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: false,
    backends: ["cpu"],
    contextWindow: 4096,
  };
```

Return it from the `vi.hoisted()` block, add it to the mocked `LOCAL_MODEL_CATALOG`, and add
`runtime: "litert-lm"` to every existing fixture (required field — the file will not typecheck
otherwise). Then the three tests, following the file's existing pattern of driving `streamSimple` and
asserting against the injected `invoke` mock:

```ts
it("passes the entry's runtime and context size to load_model", async () => {
  const { invoke, stream } = await runStreamSimple(PINNED_GGUF_ENTRY);
  await drain(stream);
  expect(invoke).toHaveBeenCalledWith(
    "plugin:local-llm|load_model",
    expect.objectContaining({
      runtime: "llama-cpp",
      contextSize: 4096,
      modelPath: expect.stringContaining("model.gguf"),
    }),
  );
});

it("omits contextSize for a litert-lm entry", async () => {
  // n_ctx is a llama.cpp load parameter; a .litertlm artifact bakes its
  // cache_length in at conversion time, so sending one would imply a knob
  // that does not exist.
  const { invoke, stream } = await runStreamSimple(PINNED_ENTRY);
  await drain(stream);
  expect(invoke).toHaveBeenCalledWith(
    "plugin:local-llm|load_model",
    expect.objectContaining({ runtime: "litert-lm", contextSize: undefined }),
  );
});

it("does not claim desktop is unsupported for a llama-cpp entry", async () => {
  // llama.cpp DOES run on desktop, so an UNSUPPORTED_PLATFORM rejection for a
  // GGUF entry means something else went wrong and must not be mislabelled as
  // "On-device models require Android".
  const { stream } = await runStreamSimple(PINNED_GGUF_ENTRY, {
    invoke: vi.fn().mockRejectedValue(new Error("UNSUPPORTED_PLATFORM: nope")),
  });
  const events = await drain(stream);
  const text = JSON.stringify(events);
  expect(text).not.toContain(DESKTOP_UNSUPPORTED_MESSAGE);
  expect(text).toContain(DOWNLOAD_FIRST_MESSAGE);
});
```

`runStreamSimple` and `drain` stand in for whatever the existing file already uses to build the
provider and collect stream events — reuse those helpers verbatim rather than adding new ones. Add a
fourth test asserting `load_model` is called **twice** when two entries share an id and soc but
differ in runtime, proving `loadedModelKey` includes the runtime.

- [ ] **Step 2: Run to verify failure**

Run: `npx vitest run tests/local-model-provider.test.ts`
Expected: FAIL on all three.

- [ ] **Step 3: Implement**

In `ensureModelLoaded` (`:299-311`), change the key and the invoke:

```ts
const modelKey = `${entry.id}:${preferred.soc}:${entry.runtime}`;
if (loadedModelKey === modelKey) return;
// ...
await deps.invoke("plugin:local-llm|load_model", {
  modelPath, backend: "auto", runtime: entry.runtime,
  contextSize: entry.runtime === "llama-cpp" ? entry.contextWindow : undefined,
});
```

Make `toReadableStreamError` take the entry's runtime so `DESKTOP_UNSUPPORTED_MESSAGE` is only
returned for a `litert-lm` entry.

- [ ] **Step 4: Run tests**

Run: `npx vitest run tests/local-model-provider.test.ts && npm test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/extensions-default/local-model-provider.ts tests/local-model-provider.test.ts
git commit -m "feat(local-llm): route the provider's model load through the entry's runtime"
```

---

### Task 8: GGUF support in the pin script

**Files:**
- Modify: `scripts/pin-local-models.mjs`
- Test: `tests/local-llm-catalog.test.ts` (extend) or a new `tests/pin-local-models.test.ts`

**Interfaces:**
- Consumes: `entry.runtime`, `artifactFileName` (Task 2); the verified repo/revision/filename/quant list (Task 1)
- Produces: `export function selectGgufSibling(siblings: {rfilename: string}[], quant: string): {rfilename: string}` — throws on multi-part, on no match, and on an ambiguous match

- [ ] **Step 1: Write the failing test**

```ts
import { selectGgufSibling } from "../scripts/pin-local-models.mjs";

const s = (...names: string[]) => names.map((rfilename) => ({ rfilename }));

it("picks the requested quant", () => {
  expect(selectGgufSibling(s("m-Q4_K_M.gguf", "m-Q8_0.gguf"), "Q4_K_M").rfilename)
    .toBe("m-Q4_K_M.gguf");
});

it("rejects a multi-part quant rather than pinning part 1", () => {
  expect(() => selectGgufSibling(s("m-Q4_K_M-00001-of-00003.gguf"), "Q4_K_M"))
    .toThrow(/multi-part/i);
});

it("throws when no sibling matches the requested quant", () => {
  expect(() => selectGgufSibling(s("m-Q8_0.gguf"), "Q4_K_M")).toThrow(/Q4_K_M/);
});

it("ignores the mmproj projector and the MTP drafter", () => {
  // Both are ordinary .gguf files sitting in the same repo. Neither is a shard
  // and neither is the weights file -- selection must be a POSITIVE quant
  // match, never "the only .gguf present".
  expect(
    selectGgufSibling(
      s("mmproj-F16.gguf", "mtp-gemma-4-E2B-it.gguf", "m-Q4_K_M.gguf"),
      "Q4_K_M",
    ).rfilename,
  ).toBe("m-Q4_K_M.gguf");
  expect(() => selectGgufSibling(s("mmproj-F16.gguf", "mtp-x.gguf"), "Q4_K_M")).toThrow(/Q4_K_M/);
});

it("ignores non-gguf siblings", () => {
  expect(() => selectGgufSibling(s("README.md", "config.json"), "Q4_K_M")).toThrow();
});
```

- [ ] **Step 2: Run to verify failure**

Run: `npx vitest run tests/pin-local-models.test.ts`
Expected: FAIL — not exported.

- [ ] **Step 3: Implement**

Match `*.gguf` siblings whose name contains the quant token, case-insensitively, as a **positive
match**. Detect `-\d{5}-of-\d{5}\.gguf$` and throw a message naming the file and saying multi-part
GGUF is out of scope for v1. Throw on more than one match rather than picking arbitrarily. Add a
`quant` field to `AuthoredModelEntry` for `llama-cpp` entries (authored, not auto-selected — it is a
quality/size tradeoff; **Q4_K_M is the floor**, below which small models emit malformed tool calls
often enough to matter).

- [ ] **Step 4: Pin the repo REVISION, not a branch**

Resolve and record the HF revision SHA for each `llama-cpp` entry, and build the download URL against
that SHA rather than `main`. Add a `revision` field to the catalog data alongside `url`.

This is load-bearing, not hygiene. Tool calling is inferred by llama.cpp's autoparser **from the chat
template embedded in the GGUF** (see the spec's "How llama.cpp actually parses tool calls"), and
publishers — unsloth especially — re-publish corrected templates in place, having previously shipped
template changes that broke tool calling. A floating pin means an upstream edit can break tool calls
on-device with no change on our side. The sha256 check would catch the *file* changing, but only
after a user has downloaded it; pinning the revision stops it at the source.

- [ ] **Step 5: Run tests and commit**

Run: `npx vitest run tests/pin-local-models.test.ts && npm test`

```bash
git add scripts/pin-local-models.mjs tests/pin-local-models.test.ts src/local-llm/catalog.ts
git commit -m "feat(local-llm): pin GGUF artifacts from Hugging Face by revision"
```

---

### Task 9: Settings UI and the cross-tab journey

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Test: `tests/e2e/local-model-settings.spec.ts` (extend)
- Test: `tests/e2e/local-model-runtime-journey.spec.ts` (create)

**Interfaces:**
- Consumes: `entry.runtime` (Task 2); provider load behaviour (Task 7)
- Produces: no new exports

`AGENTS.md` requires a journey test here: a Settings-tab action changes Chat-tab behaviour. Write the
journey spec **before** the UI change — it is the acceptance criterion.

- [ ] **Step 1: Write the journey spec first**

`tests/e2e/local-model-runtime-journey.spec.ts`, following the structure of the existing
`local-model-variant-journey.spec.ts`: seed the E2E catalog with one `litert-lm` and one `llama-cpp`
entry, mark both downloaded, select the llama.cpp model in Settings, switch to Chat, send a message,
and assert the mocked `load_model` received `runtime: "llama-cpp"` and a `model.gguf` path. Then
switch back and assert `runtime: "litert-lm"` and `model.litertlm`.

- [ ] **Step 2: Run to verify it fails**

Run: `npx playwright test tests/e2e/local-model-runtime-journey.spec.ts`
Expected: FAIL. If it fails at worker boot rather than on the assertion, suspect the environment —
run a spec you did not touch to confirm (`npx playwright install chromium` may be needed first, see
AGENTS.md).

- [ ] **Step 3: Add a runtime badge and fix the backend labels**

Render `entry.runtime` as a badge on each row. The backend label text must be runtime-scoped: NPU/GPU/CPU
for `litert-lm`, and CPU-only on Android for `llama-cpp` — showing "GPU" for a llama.cpp entry on
Android would be a lie.

Extend the E2E catalog override in `catalog.ts` with one `llama-cpp` entry so the Playwright suite can
exercise both.

- [ ] **Step 4: Run the specs**

Run: `npx playwright test tests/e2e/local-model-runtime-journey.spec.ts tests/e2e/local-model-settings.spec.ts`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/ui/LocalModelSection.tsx src/local-llm/catalog.ts tests/e2e/
git commit -m "feat(local-llm): show the engine runtime in Settings"
```

---

### Task 10: Android emulator coverage and documentation

**Files:**
- Create: `tests/android/local-llm-llama.spec.ts`
- Modify: `tests/android/global-setup.ts`
- Modify: `docs/architecture/local-llm.md`
- Modify: `AGENTS.md`

**Interfaces:**
- Consumes: everything above
- Produces: no code exports

- [ ] **Step 1: Provision a GGUF test model**

Extend `ensureLocalLlmModelCached()` to fetch a small GGUF through the same TOFU-sidecar mechanism it
already uses (HF `lfs.sha256` when present, else trust-on-first-download, cached in
`~/.cache/pidroid-test-models/`). x86_64 emulators run llama.cpp's CPU backend, so this is genuinely
runnable.

**Stay on SmolLM2-135M.** The LiteRT-LM spec already uses `litert-community/SmolLM2-135M-Instruct`,
and keeping the same model family for the GGUF path makes the two specs directly comparable and keeps
the download small — Q8_0 of a 135M model is ~140 MB, comparable to the existing artifact.
Architecture support is not in question: SmolLM2 converts to GGUF as the ordinary `llama`
architecture. Resolve the exact repo/filename at provisioning time (the TOFU mechanism already
discovers the filename from the HF API), and allow an env-var override exactly as the existing model
does.

Its tool-call sub-checks are expected to hit the documented capability-gap path — SmolLM2 is not
tool-tuned. That is fine here: real tool-calling verification is Task 6 Step 8's job, on a tool-tuned
model. Say so in a comment so a future reader does not mistake it for a plumbing failure.

- [ ] **Step 2: Write the emulator spec**

`tests/android/local-llm-llama.spec.ts`, mirroring `local-llm.spec.ts`: load the GGUF, generate, assert
text arrives, assert exactly one terminal event, assert cancellation stops the decode. Note in a
comment that SmolLM is not tool-tuned, so its tool-call sub-checks exercise the documented
capability-gap path rather than a plumbing failure.

- [ ] **Step 3: Run the emulator suite**

Run: `npm run test:android -- local-llm-llama`
Expected: PASS. If no emulator is available, see AGENTS.md — start one, and report BLOCKED only for
the emulator layer, never for a missing toolchain.

- [ ] **Step 4: Restructure the architecture doc**

`docs/architecture/local-llm.md` is titled "On-Device LLM (LiteRT-LM)" and assumes one engine
throughout. Retitle it, add a section explaining the two runtimes and how selection works, and mark
the LiteRT-LM-specific sections (prefix-delta rule, `extraContext`/`enable_thinking`, constrained
decoding, speculative decoding, the response-text scanner) as applying to that engine only. Add the
llama.cpp equivalents: token-prefix reuse (including `n_rs_seq`, why it is currently 0, and what
Task 6 measured about Qwen3.5 — version-choice decision doc §10), the
`common_chat_*` shim's template/parser path, and the `libc++_shared.so` packaging behaviour.

Add to `AGENTS.md`'s "Critical gotchas": the dual crate pin at `=0.1.153` and that it is a *floor*
we own a shim for rather than a frozen dead end; that `ANDROID_NDK_ROOT` is load-bearing for
CMake-based crates; and that a cdylib links silently with dangling `common_chat_*` symbols unless
the Rust side references `llama_cpp_2` (`scripts/check-llama-shim-symbols.sh` is the guard).

- [ ] **Step 5: Full verification**

Run: `npm test && npm run build && npm run test:e2e && source scripts/android-env.sh && cd src-tauri && cargo test && cargo check --target aarch64-linux-android`
Expected: all PASS

- [ ] **Step 6: Commit**

```bash
git add tests/android/ docs/architecture/local-llm.md AGENTS.md
git commit -m "test(local-llm): cover the llama.cpp runtime on the emulator"
```

---

## Self-review notes

- **Spec coverage:** model selection (T1), catalog runtime (T2), wire protocol + shared engine trait
  + one-engine invariant (T3), version decision (T4), Rust engine + toolchain (T5), templating/tool
  calls/prefix reuse/cancellation (T6), provider (T7), pinning (T8), UI + journey (T9), emulator +
  docs (T10). The spec's "Which models, and from where" is resolved by T1; "Version pinning" is
  decided by T4 and applied in T5 Step 1; "Build and toolchain" in T5 Steps 8–9.
- **Deliberately deferred, per the spec's v1 scope:** `mtmd` multimodal, multi-part GGUF splits,
  speculative decoding, and making `constrainedDecoding` per-model rather than global. Multimodal
  needs multi-artifact catalog entries (an `mmproj` GGUF alongside the weights). Speculative decoding
  does **not** — MTP weights are bundled in the main GGUF as `blk.%d.nextn.*` tensors and
  `MtpSpeculative` is same-model, so it is a decode-loop feature (two contexts, two-sided KV
  rollback), not a catalog one. It is the cheaper of the two follow-ups.
- **Two tasks are decision-gates, not implementation.** T1 needs real network access to
  huggingface.co and replaces the spec's explicitly-unverified model guesses; T4 chooses the crate
  version and can change T5's `Cargo.toml`. Neither should be rubber-stamped. T1 is first so its
  large downloads can run in the background for the rest of the plan.
- **Riskiest task is 6, Step 8.** The tool-calling premise is unverified at runtime. If it fails,
  that invalidates the spec's central claim rather than being a bug to patch — escalate rather than
  working around it.
