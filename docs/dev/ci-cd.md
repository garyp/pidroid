# CI/CD

How PiDroid's GitHub Actions workflows are structured, what runs when, and how to maintain them. Read this before modifying any workflow file or bumping action versions.

**Related docs:** `docs/dev/test-infrastructure.md` (what each test layer covers).

---

## Workflow Overview

| File | Trigger | What it does |
|---|---|---|
| `_fast-suite.yml` | Reusable (called by others) | typecheck + unit + Playwright E2E + cargo check/test |
| `ci.yml` | PR + push to main | Calls `_fast-suite.yml` |
| `android.yml` | Daily 04:00 UTC + `workflow_dispatch` | Android emulator suite (bash smoke) |
| `build-apk.yml` | `workflow_dispatch` + tag push (`v*.*.*`) | Fast suite gate → debug APK build → GitHub Release |
| `webdriver.yml` | `workflow_dispatch` only | WebDriver desktop integration tests |

---

## Fast Suite (`_fast-suite.yml`)

The reusable fast suite is the primary CI gate. It runs on every PR and push to main (via `ci.yml`), and also as a pre-flight gate before APK builds.

Steps:
1. Checkout, Node 24, `npm ci`.
2. Install Tauri Linux dependencies (webkit2gtk-4.1-dev, soup-3.0, etc.) — required for `cargo check` of the desktop Rust target even though the fast suite doesn't build a desktop binary.
3. Rust stable via `dtolnay/rust-toolchain@stable`.
4. Cache: `src-tauri/target` keyed on `Cargo.lock`, plus WASM bundle keyed on `bundle.lock.json`.
5. `npm run wasm:fetch` — downloads the WASM bundle (wash.wasm, coreutils.wasm, etc.) from the remote cache. Fast if the bundle.lock.json key hits.
6. `npx tsc --noEmit` — TypeScript strict check.
7. `npx vitest run` — unit tests (Node env).
8. `npx playwright install --with-deps chromium` + `npm run test:e2e` — Playwright E2E.
9. `cargo check + cargo test` — Rust type check and Rust unit tests.

Timeout: 25 minutes. The concurrency group `ci-${{ github.ref }}` with `cancel-in-progress: true` for PRs means only the latest push in a PR runs; main-branch pushes do not cancel each other.

---

## Android Emulator Suite (`android.yml`)

Runs daily and on manual trigger. Tests the bash WASM execution path on a real x86_64 Android emulator.

**WebView APK approach.** The AOSP emulator image ships an old system WebView. JSPI requires Chromium 137+. The fix: bundle a Google-signed WebView 148 APK in the repo via git-lfs at `ci/webview/com.google.android.webview_148.0.7778.120-x86_64.apk`, verify its SHA-256 at runtime, push it into the emulator, and install it with `pm install -r -d`.

**Why APKMirror, not Google's official source.** Google Play doesn't provide direct APK download URLs. APKMirror hosts Google-signed APKs (binary-identical to Play releases) with stable download URLs. The APK was downloaded manually once and committed. To bump the WebView version, see the procedure in `ci/webview/README.md`.

**Why `google_apis` target, not `default`.** The `default` AOSP target ships `com.android.webview` (AOSP WebView), not `com.google.android.webview`. The `google_apis` target ships the Google-signed variant, which matches the signing certificate of the APK in the repo. `pm install -r` requires matching signatures — installing a Google-signed APK over an AOSP-signed one would fail with `INSTALL_FAILED_UPDATE_INCOMPATIBLE`.

**Why no release signing.** The APK is built as debug only. Release signing would require a keystore, which adds key-management overhead that isn't warranted until there's a distribution plan.

**Disk space.** ubuntu-latest runners have approximately 14 GB free after system packages. The google_apis system image (~2 GB), WebView APK (143 MB), Rust cross-compile target, and emulator together approach the limit. The workflow deletes pre-installed large items (dotnet, ghc, boost, AGENT_TOOLSDIRECTORY, ghcup) before the emulator step.

**Emulator script.** The test script is written to `/tmp/run-android-tests.sh` before the emulator boots (the `android-emulator-runner` action runs each `script:` line in a separate `sh -c`; shell functions defined inline cause syntax errors). The script: roots the device, identifies the system WebView package name, verifies the bundled APK's package name matches, installs it, activates it as the WebView provider, verifies WebView version >= 137, then calls `npm run test:android:bash`.

---

## APK Build (`build-apk.yml`)

Manual trigger (`workflow_dispatch`) for any branch or commit. Tag push (`v*.*.*`) triggers automatically and publishes to GitHub Releases.

Flow:
1. Fast suite gate (calls `_fast-suite.yml` as `needs: test`).
2. Build: `npx tauri android build --apk --debug --target aarch64 --target x86_64` (64-bit only; armv7 excluded from debug builds for speed).
3. Name the APK: `pidroid-<version>-debug.apk` for tags, `pidroid-<short-sha>-debug.apk` for dispatch.
4. Upload as workflow artifact (30-day retention).
5. For tag pushes: attach to the GitHub Release via `softprops/action-gh-release@v3`.

`npx tauri android init` runs before the build step. `src-tauri/gen/android/` is gitignored and generated fresh each time. `init` is idempotent and fast (<10 s) so caching the gen tree is not worth the complexity.

---

## WebDriver Tests (`webdriver.yml`)

Manual trigger only. Builds the Tauri desktop binary (with `tauri/custom-protocol` so the frontend is embedded), runs under Xvfb + `dbus-run-session`. Too slow and resource-heavy for every PR.

The workflow installs `webkit2gtk-driver` (provides `WebKitWebDriver`) and `xvfb`. It builds the frontend with `PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1` so no API keys are needed. The binary is built in debug mode (`--features tauri/custom-protocol`).

See `docs/dev/webdriver-tests.md` for the connect-to-target architecture and local podman loop.

---

## Action Versions and Node Version

All actions use major-version pins (`@v5`, `@v6`, `@v7`). Dependabot handles minor/patch bumps. When GitHub deprecates a major version, the workflow will fail with a deprecation warning — bump to the next major at that point.

Node version is pinned at `24` (LTS). This matches the local dev environment. Do not use `lts/*` — that would silently upgrade when a new LTS drops and could break the suite if the new version has breaking changes.

---

## Bumping the Bundled WebView APK

Procedure is documented in `ci/webview/README.md`. The short version: download the new Google-signed APK for the `x86_64` ABI from APKMirror, compute its SHA-256, commit it via git-lfs, update the `android.yml` workflow to reference the new filename and SHA-256.
