# Android emulator run-sheet: file-downloader + local-llm specs — remaining items

> **Superseded by [`docs/architecture/local-llm.md`](../architecture/local-llm.md) for permanent
> reference** — that doc covers the plugin boundaries, the K2/KGP 2.4.10 toolchain requirement,
> the provider seam, the prefix-delta rule, the model storage path, test-model provisioning, and
> the MTP knob for good. This file (Task 12) is trimmed to only what's still outstanding after the
> implementation sandbox's work and the user's device-session commits. Everything else this
> runsheet used to cover — emulator setup, plugin Gradle wiring, the SmolLM-vs-Qwen3 model-repo
> exploration, generic build+install+run steps — is resolved; see
> `docs/superpowers/specs/2026-07-24-local-llm-litert-design.md`'s "Validation results
> (2026-07-25)" section for what's settled and its evidence.

## Remaining: Part 0 — pin the model catalog (network-capable session, no emulator needed)

`src/local-llm/catalog-data.json` ships with every entry `pinned: false` and its
`url`/`fileName`/`sizeBytes`/`sha256` fields `null` — every implementation-sandbox session had
`huggingface.co` proxy-blocked, so those fields could not be queried from the HF API. `npm test`
stays green either way (`tests/local-llm-catalog.test.ts` enforces the unpinned/pinned shapes
honestly). Still PENDING a network-capable session:

```bash
npm run pin-local-models
npm test -- tests/local-llm-catalog.test.ts   # now exercises the pinned-entry assertions for real
git add src/local-llm/catalog-data.json
git commit -m "chore(local-llm): pin model catalog against huggingface.co"
```

Queries the HF "tree" API per catalog repo (`litert-community/Qwen3-0.6B`, `Qwen3-8B`,
`gemma-4-E2B-it-litert-lm`), picks the largest `.litertlm` file per repo, and rewrites
`catalog-data.json` with `pinned: true` + real `fileName`/`url`/`sizeBytes`/`sha256`. Idempotent.
If a repo query 403s/404s with real network access, it's either a wrong/renamed repo id (fix
`CATALOG_REPOS` in `scripts/pin-local-models.mjs` AND the matching `AUTHORED_MODELS` entry in
`src/local-llm/catalog.ts` together — a test cross-checks the two stay in sync) or gating not yet
reflected in `requiresHfToken`.

**Not in scope for this script:** the TPU-optimized Gemma 4 Pixel-10 artifact (spec §Validation
item 3) — its exact HF location is unconfirmed; the catalog ships without it per the spec's own
fallback. If/when it's confirmed, add it to `AUTHORED_MODELS` and `CATALOG_REPOS` together.

## DONE: formal full-suite confirmation

Confirmed 2026-07-25 (x86_64 emulator, CPU backend): a clean full `npm run test:android` (K2 build
+ install + all specs) is **green — 28 spec files / 90 tests**, covering both
`tests/android/file-downloader.spec.ts` (4 tests, incl. the new path-containment cases below) and
`tests/android/local-llm.spec.ts` (6 tests: loadModel/generate/tools/long-generation/cancel/status).
Model provisioning against huggingface.co (SmolLM2-135M-Instruct) works in this session.

## Remaining: spec §Validation items 2 and 4 (Pixel 10 Pro hardware, manual)

Not runnable in an emulator or CI:

- **Item 2** — start the foreground service, `adb shell am kill` the main Activity (scenario per
  `docs/architecture/foreground-service.md`), confirm `plugin:local-llm|*` /
  `plugin:file-downloader|*` commands still dispatch from the service WebView.
- **Item 4** — measure prefill/decode throughput per backend (NPU/GPU/CPU) on a representative
  agentic prompt (long system prompt + tools), to set the default model recommendation.
- **TPU/GPU backend init for the Gemma entry** — confirm the `activeBackend` badge reflects real
  NPU/GPU initialization on Pixel 10 Pro hardware (the emulator has neither and always lands on
  `"cpu"`).
- **Tensor NPU dispatch-library bundling — ✅ VERIFIED 2026-08-07 on a Pixel 10 Pro.** The Tensor
  variant loads and runs on the NPU. Getting there needed one thing the design missed: a
  `<uses-native-library android:name="libedgetpu_litert.so">` entry, without which the bundled
  dispatch library loads but its own `dlopen` of the Tensor vendor driver is blocked by namespace
  isolation, and the process aborts. Original item below, kept for the procedure. (design:
  `docs/superpowers/specs/2026-08-03-tensor-npu-runtime-bundling-design.md`). On a **Pixel 10 Pro**,
  with hardware acceleration on, load `gemma-4-E2B-it_Google_Tensor_G5.litertlm` and confirm
  `activeBackend === "npu"` with no crash. This is the only real test of the fix — the x86_64
  emulator is arm64-blind and NPU-less, so it can only prove the absence of a `useLegacyPackaging`
  regression (`tests/android/local-llm.spec.ts` staying green). Pre-flight on device: the APK must
  have been built with `scripts/fetch-npu-runtime.sh` having run (i.e. **not** with
  `PIDROID_SKIP_NPU_RUNTIME=1`), so `libLiteRtDispatch_GoogleTensor.so` is present in the app's
  `nativeLibraryDir`; if it is missing, `loadModel({backend:"npu"})` now rejects with an explicit
  "NPU dispatch library not bundled" message and `backend:"auto"` logs the skip and falls to CPU,
  rather than crashing unattributed.

Runnable on an emulator, but **not yet covered by a spec**:

- **`AgentService` survives a process death without the Activity.** `AgentService` declares
  `external fun`s backed by `libpidroid_lib.so`, which nothing in the app's own Kotlin used to
  load — it arrived as a side effect of Tauri's generated activity code, and the service inherited
  it by sharing the process. Under `START_STICKY` the OS restarts the service *alone* after any
  process death, where `onCreate` hit `UnsatisfiedLinkError: No implementation found for void
  app.pidroid.AgentService.notifyServiceStarted()` and re-armed, looping. Observed on a Pixel 10
  Pro, 2026-08-07, after a native abort in the LLM engine; a plain low-memory kill reaches it the
  same way. Fixed by an explicit `System.loadLibrary` in the companion object.

  **Why `tests/android/foreground-service.spec.ts` does not catch it:** its restart test uses
  `forceStopApp()`, and `am force-stop` cancels pending sticky restarts — the app is then relaunched
  Activity-first, which loads the library and hides the bug. A regression spec has to kill the
  process *without* force-stop (`adb shell kill $(adb shell pidof app.pidroid)`), let START_STICKY
  restart the service on its own, and assert `UnsatisfiedLinkError` never appears in logcat while
  `AgentService` does. That was deliberately not written blind: the emulator is unavailable in the
  Claude Code sandbox (no KVM), and an unrunnable Android spec is the exact "green unit suite,
  red Android suite" trap `AGENTS.md` warns about. Write it against a live emulator.

## Task-5 threshold-tuning triage pointers

Two heuristics in `tests/android/local-llm.spec.ts` were written without ever seeing a real
LiteRT-LM stream, and are the most likely source of a false-positive red on a real device run.

**`assertDeltasLookIncremental`'s 0.6 cumulative-vs-incremental threshold.** Don't assume a
regression if this fails — the failure message prints the full per-chunk length sequence in
emission order; inspect it first:
- **Real cumulative-chunk bug**: lengths grow roughly monotonically across the *whole* sequence
  (e.g. `[1, 2, 3, 4, ..., N]`).
- **False positive** (a legitimately incremental stream with one large trailing flush — e.g. the
  engine batches its last few tokens): lengths are small and roughly flat/noisy for most of the
  sequence, with only the last one or two entries standing out (e.g. `[3, 2, 4, 3, 2, 3, 41]`).

If the printed sequence looks like the second case, raise the 0.6 multiplier (or compare the last
chunk against the sum of the *other* chunks instead of the grand total) and re-run before reporting
a regression.

**General triage table** (point failures here before assuming a logic bug in
`LiteRtLmEngineHost`/`LocalLlmPlugin` — full detail in `task-4-report.md`'s risk list):

- Any `NoSuchMethodError`/`AbstractMethodError`/`ClassCastException` crossing into
  `com.google.ai.edge.litertlm.*` → toolchain, not application logic. **Note: as of `6cda9cf` the
  K2/KGP 2.4.10 bump is already applied** (see `docs/architecture/local-llm.md`'s "K2 (KGP
  2.4.10)" section) — this triage line is about a *residual* metadata-inference mismatch under the
  now-shipped K2 toolchain, not the original 1.9-frontend `-Xskip-metadata-version-check` gap that
  bump superseded.
- `SIGSEGV`/native abort right after cancel/unload → risk #2, distinguishing
  `nativeConversationCancelProcess` (monitor bypass) from `nativeDeleteConversation`/
  `nativeDeleteEngine` (close-during-live-decode) by the native stack.
- A `console.warn`/`console.error` **CAPABILITY GAP** log (tool-call sub-check, counting
  sub-check) is **expected, tolerated behavior** on SmolLM-135M-Instruct (a non-tool-tuned model),
  not a bug — only a PLUMBING assertion failing (event shapes, terminal-event reached, incremental-
  chunk check) is a real regression.
- A 404 or "repo unreachable" error naming `PIDROID_LOCAL_LLM_MODEL_REPO` at provisioning time →
  try `litert-community/SmolLM-135M-Instruct` (no "2") as the secondary candidate, or escalate to
  `litert-community/Qwen3-0.6B` via the same env var (remember to also raise the per-test timeouts
  back up — they were sized down for SmolLM's smaller/faster profile).
- A regression to a slow `cancelGeneration`/`unloadModel` resolve, or an actual ANR, points
  straight at the executor-hop cancel work (`nativeCancelExecutor`, `captureNativeCancel` in
  `LiteRtLmEngineHost.kt`) being bypassed somewhere.

## Additions from the final review fix wave (2026-07-25)

Three more items for the device-capable session, from the post-review security/cancellation fixes:

1. **Re-measure cancel latency on-device.** The one prior observation (commit `3b5807a`) predates the abort-lifetime fix in `1311c90` — it was taken while the abort listener was effectively never attached mid-decode, so it measured the wrong path. Re-run the cancel spec and sanity-check Stop-button latency in the app.
2. **Add a `relativePath: "../escaped.bin"` rejection case** to `tests/android/file-downloader.spec.ts` (the Rust guard is unit-tested; the Kotlin canonical-prefix guard in `DownloaderPlugin.kt` is compile-verified only — a device run closes it).
3. **Confirm which `sha256` containment layer is live on-device** (lexical vs canonical — Android FUSE-backed external storage may not canonicalize; see `ensure_within_root` in the downloader plugin's `paths.rs`).

4. **Run `tests/android/session-resume.spec.ts`** (or full `test:android`) — commit `1811d37` fixed a worker-side provider-drain-before-model-resolution ordering bug found by the new local-provider restart journey; worker.ts is on AGENTS.md's mandatory Android-verification list and this sandbox has no emulator.

## Status update (2026-07-25, reported by repo owner)

**Full `test:android` emulator suite GREEN at commit `5e0ccde`.** This retires:
- the formal emulator-suite confirmation (spec Validation-results pending item);
- item 4 above (`session-resume.spec.ts` with the `1811d37` provider-drain fix — included in that run);
- the emulator halves of the cancel/risk-#14 assertions (post-`1311d90` abort fix included) and the `sha256`-containment path (`file-downloader.spec.ts`).

**Still open:**
- `npm run pin-local-models` + commit of the pinned catalog (Part 0);
- one Android re-run at commit `64d8a54` or later — the `register-provider` capability split touches `src/agent/extension-host.ts`/`worker.ts` (AGENTS.md mandatory list) and landed after the green run; targeted subset: `tests/android/extension-capabilities.spec.ts` + `tests/android/boot.spec.ts`;
- Pixel 10 Pro hardware items (spec Validation items 2 and 4: NPU/GPU backend + throughput; plugin dispatch with the main Activity destroyed);
- optional: the `relativePath: "../escaped.bin"` rejection spec (item 2 above).

## Status update (2026-07-25, automated emulator session)

Resolves most of the "Still open" list above (x86_64 emulator, CPU backend):

- **Part 0 pin — DONE, with a script fix.** `npm run pin-local-models`'s "largest `.litertlm`"
  rule pinned hardware-vendor artifacts (`Qwen3-0.6B.mediatek.mt6993`, `gemma-4-E2B-it_qualcomm_qcs8275`)
  that won't load on a Pixel Tensor TPU or the CPU emulator. Fixed `selectModelFile` to exclude
  hardware/target-specific builds (`isHardwareSpecific`) and pin the largest PORTABLE one; pinned
  `Qwen3-0.6B.litertlm` / `qwen3_8b_channelwise_int8_float32kv.litertlm` / `gemma-4-E2B-it.litertlm`
  with unit coverage. **Open follow-up:** preferring a per-SoC build on matching hardware (e.g.
  `gemma-4-E2B-it_Google_Tensor_G5.litertlm` on a Pixel — that also confirms spec Validation-item-3's
  "unconfirmed" TPU-Gemma location) is a runtime device-selection feature the single-artifact catalog
  doesn't model yet; not built.
- **`64d8a54`+ Android re-run — DONE.** Full `test:android` is green at HEAD (well past `64d8a54`):
  28 files / 90 tests, including `extension-capabilities.spec.ts` and `boot.spec.ts`.
- **`relativePath: "../escaped.bin"` rejection spec (item 2) — DONE.** Added to
  `file-downloader.spec.ts`: `start_download` rejects `../escaped.bin`, `a/../../escaped.bin`, and an
  absolute path; a companion `sha256` case rejects out-of-root and `..` paths.
- **sha256 containment layer (item 3) — DONE.** On-device, the LEXICAL layer of `ensure_within_root`
  fires for realistic escapes: `/data/local/tmp/...` → *"is outside the downloads root"*
  (`starts_with`), `<root>/../...` → *"must not contain a '..' component"*. The canonical check is
  best-effort (only runs when both paths canonicalize/exist) and isn't reached for these — so the
  lexical layer is the live guard.
- **Cancel latency (fix-wave item 1) — re-run post-`1311c90`.** `local-llm.spec.ts` cancel is green
  6/6; a prompt cancel delivers a small bounded number of already-in-flight tokens before ceasing
  (the assertion now tolerates that; the hard runaway guards — `error` terminal, nothing after it —
  stay strict).

**Still genuinely blocked (need Pixel 10 Pro hardware):** spec Validation items 2 (plugin dispatch
with the main Activity destroyed) and 4 (per-backend NPU/GPU throughput), and real NPU/GPU/TPU
`activeBackend` init — the emulator is CPU-only.

## Status update (2026-07-26, per-SoC model selection — Task 9)

**Per-SoC fallback path VERIFIED on the CPU emulator.** `tests/android/local-llm.spec.ts` gained a
new case that (a) calls the native `get_device_soc` command through the guest-js binding and (b)
feeds the real returned SoC into the pure `selectArtifact()` function (`src/local-llm/select-variant.ts`)
against `gemma-4-e2b-it` — the catalog entry with the most hardware variants (google/intel/qualcomm) —
with `preferHardwareAcceleratedModels` on.

- **Emulator SoC observed:** `{"socManufacturer":"AOSP","socModel":"ranchu","hardware":"ranchu","board":"goldfish_x86_64"}`
  — as expected, this is a synthetic AVD identity that matches no real vendor family.
- **Result:** `selectArtifact()` resolves to `"portable"` — confirms selection never blocks (no
  vendor SKU URL is dangling/unreachable) and never mis-picks a wrong vendor SKU on hardware that
  isn't a real match, which is exactly the CI-emulator guarantee the per-SoC selection design
  depends on (real hardware-accelerated selection+load on a matching vendor SoC is NOT exercised
  here — see below).
- **Bug found and fixed along the way:** `get_device_soc` had been wired into the Rust command
  handler, `desktop.rs`/`mobile.rs`, the Kotlin plugin, and the guest-js binding, but was never added
  to `tauri-plugin-local-llm`'s `build.rs` `COMMANDS` list or `permissions/default.toml`. Tauri's
  Android IPC ACL therefore rejected every call with `"local-llm.get_device_soc not allowed. Command
  not found"` — a gap invisible to unit/desktop tests since the ACL is generated/enforced at the
  Tauri IPC layer, not in the plugin's own Rust/Kotlin logic. Fixed by adding `"get_device_soc"` to
  `build.rs`'s `COMMANDS` and `"allow-get-device-soc"` to `permissions/default.toml`, then rebuilding
  to regenerate `permissions/autogenerated/commands/get_device_soc.toml` + `reference.md` + the
  permission schema.
- **Full suite regression:** `npx vitest run --config vitest.android.config.ts` is green — **28 spec
  files / 93 tests** (up from the prior 90 by the 3 new cases: the SoC test here plus the
  `relativePath`/`sha256` containment cases already landed).

**Still deferred to a manual Pixel 10 Pro session (this task does not attempt it):** actually
selecting AND loading a hardware-accelerated (Tensor/NPU) variant via `selectArtifact()` +
`loadModel({backend: "npu"|"auto"})` on real matching vendor hardware, and confirming `activeBackend`
reports non-`"cpu"`. The CPU-only x86_64 emulator cannot exercise this by construction — it has no
NPU/GPU and its synthetic Build fields will never match a vendor family regex in
`deviceVendor()`.
