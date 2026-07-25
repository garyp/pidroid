# Android emulator run-sheet: file-downloader + local-llm specs

> Interim run instructions for the two device-dependent specs added by the local-LLM work.
> Generated from the implementation task reports; Task 12 consolidates this into docs/dev/.

## Part 0: Pin the model catalog (network-capable session, no emulator needed)

`src/local-llm/catalog-data.json` (Task 6) ships with every entry `pinned: false`
and its `url`/`fileName`/`sizeBytes`/`sha256` fields `null` — the implementation
sandbox has `huggingface.co` proxy-blocked, so those fields could not be
queried from the HF API at authoring time. `tests/local-llm-catalog.test.ts`
enforces this honestly (unpinned entries must have all four fields null
together; pinned entries, once any exist, must have a real
`https://huggingface.co/` URL, a 64-hex sha256, and a positive size), so
`npm test` stays green either way.

Do this once network access to huggingface.co is available (first thing in
this checkpoint, before the emulator steps below — nothing else in this
run-sheet depends on it, but Settings download UI / Task 9 testing is more
meaningful against a pinned catalog):

```bash
npm run pin-local-models
```

This queries the Hugging Face "tree" API for each catalog repo
(`litert-community/Qwen3-0.6B`, `litert-community/Qwen3-8B`,
`litert-community/gemma-4-E2B-it-litert-lm`), picks the largest `.litertlm`
file per repo (see `scripts/pin-local-models.mjs`'s header comment for the
documented selection rule), and rewrites `catalog-data.json` in place with
`pinned: true` and the real `fileName`/`url`/`sizeBytes`/`sha256` (sha256
comes from the HF LFS blob's `oid`, which is a real sha256 — no fabricated
hashes). It's idempotent — re-running against unchanged upstream repos
produces byte-identical output — so it's safe to re-run if a model's
published file ever changes.

After it succeeds:
```bash
npm test -- tests/local-llm-catalog.test.ts   # now exercises the pinned-entry assertions for real
git status --porcelain src/local-llm/catalog-data.json
git add src/local-llm/catalog-data.json
git commit -m "chore(local-llm): pin model catalog against huggingface.co"
```

If a repo query 403s/404s even with real network access, the script fails
loudly naming the repo — that's either a genuinely wrong/renamed repo id
(fix `CATALOG_REPOS` in `scripts/pin-local-models.mjs` AND the matching
`AUTHORED_MODELS` entry in `src/local-llm/catalog.ts` together, the test
suite cross-checks the two stay in sync) or a repo requiring
`HF_TOKEN`/gating not yet reflected in `requiresHfToken`.

**Not pinned, and deliberately out of scope for this script:** the
TPU-optimized Gemma 4 Pixel-10 artifact (spec §Validation item 3). Its exact
Hugging Face location could not be confirmed from the implementation
sandbox; per the spec's own fallback for that case, Task 6 shipped the
catalog without it. Task 12 records this omission in the spec's validation
log.

## Part 1: tests/android/file-downloader.spec.ts

Prerequisites: Android SDK + platform-tools installed (`ANDROID_HOME` or `$HOME/Android/Sdk`), an AVD created, `JAVA_HOME` defaulting fine (or export `JAVA_HOME=/usr/lib64/jvm/java-21-openjdk-21` or your own JDK 21).

```bash
# 1. Start (or confirm) an emulator is running.
$HOME/Android/Sdk/platform-tools/adb devices   # must list at least one device
# if empty:
emulator -avd <your-avd-name> -no-snapshot-load &
$HOME/Android/Sdk/platform-tools/adb wait-for-device

# 2. First time only (or after a fresh checkout/worktree): regenerate gen/android
#    and confirm the plugin's Gradle project gets wired in without the sync
#    script clobbering it (Step 5 validation this session couldn't run).
npm install
npm run android:init
grep -n "file-downloader" src-tauri/gen/android/tauri.settings.gradle
grep -n "file-downloader" src-tauri/gen/android/app/tauri.build.gradle.kts
# Expected: both files reference the plugin (an `include ':tauri-plugin-file-downloader'`
# line + projectDir pointing at src-tauri/plugins/tauri-plugin-file-downloader/android,
# and an `implementation(project(":tauri-plugin-file-downloader"))` line respectively).
# If either grep comes back empty, something regressed in the plugin's build.rs
# android_path() wiring (Task 1) or Tauri's own gradle-file generation — not
# something sync-android-sources.sh could have caused (see the report's Step 5/6
# analysis for why).

# 3. Build + install the debug APK and run just this spec:
npx vitest run tests/android/file-downloader.spec.ts --config vitest.android.config.ts
# (this is NOT `npm run test:android` — that runs the ENTIRE suite. Use the
# targeted `test:android:deep-link`-style invocation instead, e.g. add a
# `test:android:file-downloader` npm script analogous to the existing
# `test:android:deep-link` if you want a one-liner, or just:)
npm run test:android:build && npm run test:android:install && \
  npx vitest run --config vitest.android.config.ts tests/android/file-downloader.spec.ts
```

**Expected pass criteria:**
- Global setup succeeds (Vite dev server up, `adb reverse tcp:1420` succeeds, warm-up boot completes).
- Test 1 ("downloads a file end-to-end...") passes: `hasRunningWithBytes` is `true`, final event is `"complete"` with a non-empty `absolutePath`, the on-device `sha256` matches the host-side hash of `tests/android/fixtures/download-1mb.bin`, and `listDownloads()` contains the completed entry.
- Test 2 ("cancelDownload immediately after start...") passes: no `"complete"` event observed, and the cancelled download's id is absent from `listDownloads()`.


## Part 2: tests/android/local-llm.spec.ts


**Default test model (fix round 1): SmolLM-135M-Instruct, not Qwen3-0.6B.**
See "Fix round 1" below for the full rationale. Qwen3-0.6B is the documented
escalation path (env overrides, no code change) if SmolLM proves too
unreliable for whatever you're investigating.

### 1. One-time model provisioning (needs real network access to huggingface.co)

If the emulator-session machine can reach `huggingface.co` (this sandbox
could not — see above), nothing manual is needed: just run the suite and
`ensureLocalLlmModelCached()` in `tests/android/global-setup.ts` downloads and
caches the model automatically the first time. It lands at:

```
$HOME/.cache/pidroid-test-models/<discovered-filename>.litertlm
$HOME/.cache/pidroid-test-models/litert-community__SmolLM2-135M-Instruct.meta.json
```

**The default repo id, `litert-community/SmolLM2-135M-Instruct`, is an
educated guess, NOT independently verified** — huggingface.co could not be
reached from this sandbox to confirm it against the litert-community org's
actual file listing. Two candidates are plausible from public knowledge of
the HuggingFaceTB/SmolLM2 family:
- `litert-community/SmolLM2-135M-Instruct` (the default — "2" generation,
  more likely to be the one a community converter targeted)
- `litert-community/SmolLM-135M-Instruct` (no "2" — secondary candidate if
  the default 404s)

If the default repo id is wrong, provisioning fails **loudly**, naming
`PIDROID_LOCAL_LLM_MODEL_REPO` explicitly in the error message (including a
dedicated 404-specific message distinguishing "wrong repo id" from "network
down"). Point it at whichever id turns out to be correct:

```bash
export PIDROID_LOCAL_LLM_MODEL_REPO=litert-community/SmolLM-135M-Instruct   # if the default 404s
```

**Escalating to Qwen3-0.6B** (if SmolLM proves too unreliable — most likely
for tool-calling coverage, see the spec's test-3 comments):
```bash
export PIDROID_LOCAL_LLM_MODEL_REPO=litert-community/Qwen3-0.6B
# PIDROID_LOCAL_LLM_MODEL_FILENAME optional — only needed if the picker's
# generic-filename heuristic doesn't land on the right sibling for that repo.
```
Remember to also revert the timeout reductions this fix round made (see
"Fix round 1" below) if you escalate — they were sized down for SmolLM's
smaller/faster profile.

If the target machine is *also* network-restricted, pre-populate manually:
```bash
mkdir -p ~/.cache/pidroid-test-models
curl -sS https://huggingface.co/api/models/litert-community/SmolLM2-135M-Instruct   # inspect
                                          # siblings, pick a non-vendor-suffixed .litertlm file
                                          # (try litert-community/SmolLM-135M-Instruct if this 404s)
curl -L -o ~/.cache/pidroid-test-models/<filename> \
  https://huggingface.co/litert-community/SmolLM2-135M-Instruct/resolve/main/<filename>
sha256sum ~/.cache/pidroid-test-models/<filename>
cat > ~/.cache/pidroid-test-models/litert-community__SmolLM2-135M-Instruct.meta.json <<EOF
{"filename": "<filename>", "sha256": "<sha256 from above>"}
EOF
```
`PIDROID_LOCAL_LLM_MODEL_FILENAME=<filename>` forces which sibling the
picker chooses — but **only takes effect on the network path**: if a valid
cache + sidecar meta file already exists for the current `MODEL_REPO`, it's
used as-is and the override is silently skipped. Delete the sidecar meta
file above (or the whole `~/.cache/pidroid-test-models/` directory) first if
you need to re-pin a different file.

### 2. Build + install + run

```bash
export ANDROID_HOME=$HOME/Android/Sdk \
       NDK_HOME=$HOME/Android/Sdk/ndk/27.1.12297006 \
       JAVA_HOME=$(dirname $(dirname $(readlink -f $(which javac))))

# Emulator must already be running (x86_64 image — no NPU/GPU, backend
# must land on "cpu"; arm64-v8a would also work for the ABI but wasn't
# what test:android:build targets).
adb devices   # confirm a device is attached

npm run test:android            # full suite, includes local-llm.spec.ts + model warm-up
# or, once the APK is already built+installed and the model already cached:
npx vitest run tests/android/local-llm.spec.ts --config vitest.android.config.ts
```

Note: the debug APK is **~236 MB** (per Task 4's report), so `test:android:install`
is slow. The model push itself should now be noticeably lighter than
originally planned (~100-140 MB for SmolLM vs. Qwen3-0.6B's larger footprint),
but a push+run-as-cp fallback still double-copies on-device — budget extra
wall-clock for the very first run regardless.

### 3. Expected pass criteria per test

Per-test timeouts were reduced this fix round (see "Fix round 1") now that
the default model is much smaller/faster than originally planned — **if you
escalate to Qwen3-0.6B via `PIDROID_LOCAL_LLM_MODEL_REPO`, budget more time
everywhere**, especially the `beforeAll` push and the long-generation tests.

| Test | Pass looks like |
|---|---|
| `loadModel` | resolves `{activeBackend: "cpu"}` within ~90s |
| `generate` basic | ≥1 `text_delta`, then `done`; concatenated text non-empty; last-chunk-length (PLUMBING) check passes |
| tools plumbing + round trip | PLUMBING sub-check always reaches `done`; round-trip sub-check (CAPABILITY-DEPENDENT) either completes a full tool round-trip (`tool_call` → `toolResult` → `done`) or logs a `console.warn` capability-gap and still reaches a terminal event — **on SmolLM-135M-Instruct (a non-tool-tuned model), the warning path is the EXPECTED outcome, not a red flag**; only the deterministic plumbing sub-check failing is a real regression |
| long generation stress test | PLUMBING phase (open-ended prompt): reaches `done`, ≥1 `text_delta`, last-chunk-length check passes, and (soft) a `usage`-vs-chunk-count ratio diagnostic; CAPABILITY-DEPENDENT phase (counting 1..40): reaches `done` (hard), full compliant sequence is best-effort — a `console.error` capability-gap log on SmolLM is tolerated, not a failure |
| cancel | terminal event is `error` (message "cancelled"); zero events after it; delta count unchanged across the settle window; `cancelGeneration` resolves <2s; fresh post-cancel generation still produces real text; stale repeated cancel doesn't kill it; `unloadModel` <15s; reload succeeds; no ANR in logcat |
| `status()` responsiveness | resolves <2s with `loaded: true` while a generation streams in the background |

> **TUNE THE THRESHOLD FIRST, don't assume a regression** (last-chunk-length
> checks above). The 0.6 cumulative-vs-incremental threshold in
> `assertDeltasLookIncremental` (`tests/android/local-llm.spec.ts`) has never
> been run against a real LiteRT-LM stream — it's a heuristic, not a
> validated constant. If this specific check fails on the first real device
> run (on either the basic-generate test or the long-generation stress
> test), the failure message prints the full per-chunk length sequence (in
> emission order) — inspect it before treating the red as a real bug:
> - **Real cumulative-chunk bug**: lengths grow roughly monotonically across
>   the *whole* sequence (e.g. `[1, 2, 3, 4, ..., N]`).
> - **False positive** (a legitimately incremental stream with one large
>   trailing flush — e.g. the engine batches its last few tokens): lengths
>   are small and roughly flat/noisy for most of the sequence, with only the
>   last one or two entries standing out (e.g. `[3, 2, 4, 3, 2, 3, 41]`).
>
> If the printed sequence looks like the second case, raise the 0.6
> multiplier (or compare the last chunk against the sum of the *other*
> chunks instead of the grand total) and re-run — do not report this as a
> risk-#11 regression without checking the data first.

### 4. Triage on failure

Point failures at task-4-report.md's risk list and "RISKS FOR TASK 5" /
"Updated instructions for Task 5" sections — in particular:
- Any `NoSuchMethodError`/`AbstractMethodError`/`ClassCastException` crossing
  into `com.google.ai.edge.litertlm.*` → the KGP `>= 2.3.0` toolchain escape
  hatch (README "Toolchain"), not a logic bug in `LlmEngineHost`/`LocalLlmPlugin`.
- `SIGSEGV`/native abort right after cancel/unload → risk #2, distinguishing
  `nativeConversationCancelProcess` (monitor bypass) from
  `nativeDeleteConversation`/`nativeDeleteEngine` (close-during-live-decode)
  by the native stack.
- A `console.warn`/`console.error` **CAPABILITY GAP** log (test 3's tool-call
  sub-check, test 4's counting sub-check) is **expected, tolerated behavior**
  on SmolLM-135M-Instruct, not a bug — only a PLUMBING assertion failing
  (event shapes, terminal-event reached, incremental-chunk check, the
  model-agnostic usage-ratio `console.error` in test 4's phase 1) is a real
  regression. See each test's inline comments for the exact plumbing/
  capability split.
- A 404 or "repo unreachable" error naming `PIDROID_LOCAL_LLM_MODEL_REPO` at
  provisioning time → the guessed SmolLM repo id is wrong; try the secondary
  candidate id above, or escalate straight to Qwen3-0.6B.
- A regression to a slow `cancelGeneration`/`unloadModel` resolve, or an
  actual ANR, points straight at the fix-round-2/3 executor-hop work
  (`nativeCancelExecutor`, `captureNativeCancel`) being bypassed somewhere.

