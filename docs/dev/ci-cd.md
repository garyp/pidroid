# CI/CD

How PiDroid's GitHub Actions workflows are structured, what runs when, and how to maintain them. Read this before modifying any workflow file or bumping action versions.

**Related docs:** `docs/dev/test-infrastructure.md` (what each test layer covers).

---

## Workflow Overview

| File | Trigger | What it does |
|---|---|---|
| `_fast-suite.yml` | Reusable (called by others) | typecheck + unit + cargo check/test |
| `ci.yml` | PR + push to main | Calls `_fast-suite.yml` |
| `android-build.yml` | PR + push to main + daily 03:00 UTC + `workflow_dispatch` | `cargo check` for `aarch64-linux-android`; debug APK build (non-PR only) |
| `playwright.yml` | Daily 04:00 UTC + `workflow_dispatch` | Playwright E2E (Chromium) |
| `android.yml` | Daily 04:00 UTC (skipped if `main` is unchanged since the last run) + `workflow_dispatch` | Android emulator suite (build, install, then all `tests/android` specs) |
| `build-apk.yml` | `workflow_dispatch` + tag push (`v*.*.*`) | Fast suite gate → debug APK build → GitHub Release |

---

## Fast Suite (`_fast-suite.yml`)

The reusable fast suite is the primary CI gate. It runs on every PR and push to main (via `ci.yml`), and also as a pre-flight gate before APK builds.

The suite is split into two parallel jobs so wall-clock time is bounded by the slowest job rather than their sum:

| Job | Steps | Timeout |
|---|---|---|
| `js` | checkout → npm ci → typecheck → unit tests | 15 min |
| `rust` | checkout → npm ci → Tauri Linux deps → Rust setup → sccache → cargo check + test | 20 min |

Each job runs independently on a fresh `ubuntu-latest` runner. Neither job fetches any WASM bundle — the only WASM PiDroid ships is the QuickJS module pulled from npm (`@jitl/quickjs-wasmfile-release-sync`), emitted into the Vite bundle at build time; unit tests inline WASM bytes as literals or mock the `invoke` function. The Rust build cache (sccache plus the Cargo registry cache) lives only in the `rust` job; it saves only on pushes to main to avoid cache churn from PRs.

**Path-filtered jobs (`ci.yml` only).** `_fast-suite.yml` takes two `workflow_call` inputs, `run_js` and `run_rust`, both `boolean` and defaulting to `true`. `ci.yml` runs a `changes` job first (`dorny/paths-filter@v3`) that classifies the diff and passes the results as `run_rust` / `run_js` into the `fast` job's `with:`:

| Filter | Paths | Why |
|---|---|---|
| `rust` | `src-tauri/**`, `package.json`, `package-lock.json`, `.nvmrc`, `.github/workflows/_fast-suite.yml`, `.github/workflows/ci.yml` | `package.json` defines the `rust:ci` script itself; `build.rs` bundles `node_modules/@earendil-works/pi-coding-agent/{docs,examples,README.md}` via `include_bytes!`, so a lockfile bump changes what the Rust binary embeds |
| `ts` | `src/**`, `tests/**`, `package.json`, `package-lock.json`, `tsconfig.json`, `tsconfig.node.json`, `vite.config.ts`, `vitest.config.ts`, `.nvmrc`, `.github/workflows/_fast-suite.yml`, `.github/workflows/ci.yml` | `vitest.config.ts` imports and `mergeConfig`s `vite.config.ts`; `tsconfig.node.json` type-checks both config files directly |

`.nvmrc` and the two workflow files themselves are in both filters: a Node bump or a change to the fast-suite/CI logic should exercise both jobs rather than silently relying on whatever else happened to be in the diff. A PR that only touches `src-tauri/` (and none of the shared files above) skips the `js` job, and vice versa; a PR touching neither skips both (e.g. docs-only); a PR touching both — or any shared file — runs both. `build-apk.yml` calls `_fast-suite.yml` with no `with:` block, so both jobs always run there — the APK build gate gets the full suite regardless of what changed.

The `changes` job declares `permissions: { contents: read, pull-requests: read }`. `dorny/paths-filter` fetches the PR's changed-file list via the GitHub API on `pull_request` events, which needs `pull-requests: read` on the job token — without it the step fails with `Resource not accessible by integration`.

Playwright E2E tests do **not** run on PRs. They run nightly and on demand via `playwright.yml`.

**Why the `rust` job needs Node/npm.** `cargo check` and `cargo test` are invoked through the `npm run rust:ci` script, so the job needs npm on PATH. The `cargo test` suite uses inlined byte literals for its WASM fixture; it does not read from any wasm directory, so there is nothing to fetch for CI.

**Why Tauri Linux deps only in `rust`.** The `libwebkit2gtk-4.1-dev` family is required by `cargo check` of the desktop Rust target (wry pulls them in via pkg-config). The `js` and `e2e` jobs never invoke cargo, so they skip the ~90 s apt install.

The concurrency group `ci-${{ github.ref }}` with `cancel-in-progress: true` for PRs (set in `ci.yml`) means only the latest push in a PR runs; main-branch pushes do not cancel each other.

---

## Android Build (`android-build.yml`)

Compile-only Android coverage. No device involved — see `android.yml` for that.

| Job | Trigger | What it catches | Cost |
|---|---|---|---|
| `cargo-check-android` | PR / push touching the Android inputs, plus nightly and manual | Breakage in `#[cfg(target_os = "android")]` Rust — the whole JNI surface | ~3-5 min warm |
| `apk-build` | push to main, nightly, manual dispatch — never PRs | Kotlin, `AndroidManifest.xml`, `res/xml/**`, `app/*.pro`, `@JvmStatic` signature drift | ~15-20 min |

**`apk-build` vs `build-apk.yml` — both end in an APK, but they are not the same artifact.** `apk-build` runs `test:android:build`: **x86_64 only**, with `PIDROID_MOCK_LLM=1` and `PIDROID_TEST_SEAM=1`. That is byte-for-byte what the nightly emulator installs, which is exactly the point — a green build here means `android.yml` will not fail at its first step — but it answers a mock LLM, exposes `window.__pidroidTest`, and is the wrong ABI for a phone. Its uploaded artifact is named `…-TESTSEAM-do-not-distribute` for that reason. `build-apk.yml` runs `build:apk`: **both 64-bit ABIs**, no test seams, gated on the fast suite, and attached to a GitHub Release on a `v*.*.*` tag. That is the shippable one.

Filtering is a `dorny/paths-filter` job + a job-level `if:`, not a workflow-level `paths:` — the same shape `ci.yml` uses, and for the same reason: a workflow skipped by `paths:` reports no status at all, so it can never be a required check (the PR waits forever on a status that never arrives), whereas a job skipped by `if:` reports success. The filter list mirrors `ci.yml`'s `rust` filter, lockfiles included, because `build.rs` `include_bytes!`s files out of `node_modules`.

`apk-build` shares `android.yml`'s cargo cache key on purpose: it runs the identical `test:android:build` for the identical target, so a post-merge run warms the nightly emulator job rather than competing with it for the repo's 10 GB cache budget.

**Why this is separate from the fast suite.** `npm run rust:ci` is `cargo check`/`cargo test` for the **host** target, and host compilation skips every `#[cfg(target_os = "android")]` block. Before this workflow existed, nothing pre-merge ever compiled the Android-only Rust, and the Kotlin/resources were compiled only as a side effect of `android.yml` running `test:android` → `test:android:build` — nightly, inside the emulator job, where a compile failure reads as an "infra" verdict instead of at merge time.

**Cross-compile env.** `tauri android build` sets the cc-rs/linker env itself via cargo-mobile2; a bare `cargo check --target` does not, so the job exports `CC_aarch64_linux_android` and friends from the NDK preinstalled on the runner image. The `-android24-` clang wrapper must track `minSdk` in `src-tauri/android/app/build.gradle.kts`.

To trigger on demand: **Actions → Android build → Run workflow**.

## Playwright E2E (`playwright.yml`)

Runs daily at 04:00 UTC and on manual trigger. Installs Chromium via `npx playwright install --with-deps chromium` and runs the full `npm run test:e2e` suite. Playwright does not run on PRs — moved here to keep PR feedback fast.

**Watch the wall-clock.** The suite runs with `workers: 1` (OPFS quotas are per-origin) and `retries: 2` on CI, so runtime grows linearly with spec count *and* balloons exactly when tests fail. On 2026-07-24 it used 17m52s of a 20 min budget; the next night it went over and the run came back **cancelled**, not failed — no red check, no E2E signal, and it stayed that way until someone looked.

Two changes came out of that, and the order matters:

1. `playwright.config.ts` sets `globalTimeout` to 40 min on CI — *below* the job budget. Playwright now hits its own ceiling first and exits non-zero with a report and a "global timeout exceeded" message, instead of the runner killing the job and leaving nothing behind.
2. `timeout-minutes` is 45, purely as the backstop behind that.

A failed run also uploads `playwright-report/` and `test-results/` as an artifact — `trace: retain-on-failure` and `screenshot: only-on-failure` were already configured, and were being thrown away.

If the suite approaches 40 min again, shard it (`--shard=i/n` across parallel jobs) rather than raising either number. And note that nothing notifies on a failed nightly: someone has to look, or a failure step has to open an issue.

To trigger on demand: **Actions → Playwright E2E → Run workflow**.

## Android Emulator Suite (`android.yml`)

Runs daily at 04:00 UTC and on manual trigger. The scheduled run is skipped when `main`'s HEAD equals the `head_sha` of the last completed run of this workflow (any outcome; the `changes` job does the comparison), so an unchanged, already-red commit isn't re-run for nothing. Manual dispatch always runs. Because the comparison ignores outcome, a red commit is not retried by the schedule: re-run it via **Actions → Android (emulator) → Run workflow**. A skipped night shows as a green run with a `::warning::` annotation. If the lookup API call fails, the gate fails open and runs the suite. Builds the test APK, then runs all `tests/android/**/*.spec.ts` on a real x86_64 Android emulator.

To trigger on demand: **Actions → Android (emulator) → Run workflow**.

**WebView APK approach.** The AOSP emulator image ships an old system WebView. PiDroid needs a current Chromium WebView for the features it relies on (OPFS sync access handles, WASM instantiation, and current CSP semantics). The fix: bundle a Google-signed WebView 148 APK in the repo via git-lfs at `ci/webview/com.google.android.webview_148.0.7778.120-x86_64.apk`, verify its SHA-256 at runtime, push it into the emulator, and install it with `pm install -r -d`.

**Why APKMirror, not Google's official source.** Google Play doesn't provide direct APK download URLs. APKMirror hosts Google-signed APKs (binary-identical to Play releases) with stable download URLs. The APK was downloaded manually once and committed. To bump the WebView version, see the procedure in `ci/webview/README.md`.

**Why `google_apis` target, not `default`.** The `default` AOSP target ships `com.android.webview` (AOSP WebView), not `com.google.android.webview`. The `google_apis` target ships the Google-signed variant, which matches the signing certificate of the APK in the repo. `pm install -r` requires matching signatures — installing a Google-signed APK over an AOSP-signed one would fail with `INSTALL_FAILED_UPDATE_INCOMPATIBLE`.

**Why no release signing.** The APK is built as debug only. Release signing would require a keystore, which adds key-management overhead that isn't warranted until there's a distribution plan.

**Disk space.** ubuntu-latest runners have approximately 14 GB free after system packages. The google_apis system image (~2 GB), WebView APK (143 MB), Rust cross-compile target, and emulator together approach the limit. The workflow deletes pre-installed large items (dotnet, ghc, boost, AGENT_TOOLSDIRECTORY, ghcup) before the emulator step.

**Emulator script.** The test script is written to `/tmp/run-android-tests.sh` before the emulator boots (the `android-emulator-runner` action runs each `script:` line in a separate `sh -c`; shell functions defined inline cause syntax errors). The script: roots the device, identifies the system WebView package name, verifies the bundled APK's package name matches, installs it, activates it as the WebView provider, verifies WebView version >= 137, then installs the pre-built APK and runs vitest.

**Build happens before the emulator.** `npm run test:android:build` runs as its own step with no emulator running, then the Gradle daemons are stopped. Building concurrently with a software-rendered QEMU on the 2-core runner starved the emulator (`detected a hanging thread 'QEMU2 …'`, dropped `adb`, and eventually a runner shutdown signal). The emulator script therefore runs `test:android:install` + `vitest`, never `npm run test:android`.

**No retry.** There is a single emulator attempt (suite capped at 40 min). The old fresh-VM retry never rescued a deterministic failure and doubled the cost of an infra one.

---

## APK Build (`build-apk.yml`)

Manual trigger (`workflow_dispatch`) for any branch or commit. Tag push (`v*.*.*`) triggers automatically and publishes to GitHub Releases.

Flow:
1. Fast suite gate (calls `_fast-suite.yml` as `needs: test`).
2. Build: `npx tauri android build --apk --debug --target aarch64 --target x86_64` (64-bit only; armv7 excluded from debug builds for speed).
3. Name the APK: `pidroid-<version>-debug.apk` for tags, `pidroid-<short-sha>-debug.apk` for dispatch.
4. Upload as workflow artifact (30-day retention).
5. For tag pushes: attach to the GitHub Release via `softprops/action-gh-release@v3`.

`npm run android:init` (= `tauri android init && android:sync-sources`) runs before the build step. `src-tauri/gen/android/` is gitignored and generated fresh each time. `init` is idempotent and fast (<10 s) so caching the gen tree is not worth the complexity.

---

## Action Versions and Node Version

All actions use major-version pins (`@v5`, `@v6`, `@v7`). Dependabot handles minor/patch bumps. When GitHub deprecates a major version, the workflow will fail with a deprecation warning — bump to the next major at that point.

Node version is read from `.nvmrc` via `node-version-file: '.nvmrc'` in all `setup-node` steps. To bump Node, update `.nvmrc` — the workflows pick it up automatically. Do not hardcode the version in workflow files.

---

## Bumping the Bundled WebView APK

Procedure is documented in `ci/webview/README.md`. The short version: download the new Google-signed APK for the `x86_64` ABI from APKMirror, compute its SHA-256, commit it via git-lfs, update the `android.yml` workflow to reference the new filename and SHA-256.
