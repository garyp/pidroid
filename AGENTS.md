# AGENTS.md

This file provides guidance to AI agents when working with code in this repository.

## What this project is

PiDroid is a native mobile (Android-first) UI for the [Pi AI coding agent](https://pi.dev), running entirely on-device. Tauri 2.x shell (Rust + WebView), React 19 UI, and `@earendil-works/pi-coding-agent` running inside a Web Worker. Currently through Phase 4a (sessions + OPFS persistence); phase plans live in `docs/superpowers/plans/` — read `2026-05-17-pidroid-phases-overview.md` for the roadmap and what each phase deferred.

## Commands

- `npm test` — vitest, `tests/**/*.test.ts`, node env (default suite; keep green)
- `npx vitest run tests/<name>.test.ts` — single file
- `npx vitest -t "<pattern>"` — single test by name
- `npm run test:e2e` — Playwright; spawns Vite with `PIDROID_MOCK_LLM=1` + `PIDROID_TEST_SEAM=1` (only Tauri IPC is mocked; real React/RPC/worker/OPFS stack)
- `npm run test:android` — builds + installs debug APK on an already-running emulator, then runs `tests/android/**/*.spec.ts` against it
- `npm run dev` — browser-only Vite (no Tauri APIs)
- `npm run tauri dev` — Tauri desktop dev (needs WebKitGTK)
- `npm run android:dev` / `android:build` — Android; pre-scripts fetch WASM then run `android:sync-sources` (rsyncs `src-tauri/android/` → `src-tauri/gen/android/`). `JAVA_HOME` defaults to `/usr/lib64/jvm/java-21-openjdk-21` if unset.
- `npm run build` — `tsc --noEmit && vite build` (type-checks only; no `.js` files emitted)
- `cargo test` / `cargo check` — from `src-tauri/`

## Critical gotchas (read these before editing)

**CI: PR check + nightly emulator + manual APK builds.** The fast suite runs on every PR + push to main. The Android emulator suite runs nightly + on `workflow_dispatch`. APK builds can be triggered manually from the Actions tab for any commit; tag pushes (`v*.*.*`) auto-publish to GitHub Releases. Debug APKs only (no release signing yet).

**Test seam flags.**
- `PIDROID_MOCK_LLM=1` — swaps the worker's `./llm-fetch` import for `src/stubs/llm-fetch-mock.ts` (canned SSE responses; no real LLM calls).
- `PIDROID_TEST_SEAM=1` — exposes `window.__pidroidTest` (set/get/removeCredential and similar helpers) so browser/emulator tests can drive auth state without a UI.
Both Playwright (`playwright.config.ts`) and the Android vitest global setup (`tests/android/global-setup.ts`) set these flags.

**Compiled JS artifacts (manual `tsc -b` runs).** `npm run build` uses `tsc --noEmit` so no `.js` files are emitted. If you run `tsc -b` directly it _will_ drop `.js` files next to `.ts` sources (gitignored but persistent). Vite and vitest both prefer `.ts/.tsx`; Playwright matches `*.spec.ts`. If a test appears to run twice, check for a stale `.js` twin left by a manual `tsc -b`.

**Worker import order matters.** `src/agent/worker.ts` imports `../stubs/process-shim`, then `./worker-tauri-proxy`, then sets `globalThis.fetch = llmFetch` before any other import. These run before `@tauri-apps/api` or `pi-coding-agent` evaluate. Do not reorder.

**Workers don't get `__TAURI_INTERNALS__` on Android.** Wry only injects it into the main document. `src/agent/worker-tauri-proxy.ts` installs a worker-side stub that postMessages to `src/lib/worker-tauri-host.ts` on the main thread. `attachWorkerTauriHost(worker)` must run **before** `new PiRpcClient(worker)` — see `src/App.tsx`.

**`llm_set_active_provider` must run on the main thread** (workers have no Tauri IPC for one-shot setup) — it's invoked from `App.tsx` after credential migration.

**Android custom sources (shadow-dir pattern):** All custom Android files live in `src-tauri/android/`, mirroring the layout of `src-tauri/gen/android/`. Before every Android build, `scripts/sync-android-sources.sh` rsyncs that tree into `src-tauri/gen/android/` (invoked via the `pre-android:dev`, `pre-android:build`, and `pretest:android:build` npm hooks). The entire `src-tauri/gen/` directory is gitignored. Edit only in `src-tauri/android/` — never in `gen/`.

The shadow tree currently contains:
- `app/src/main/AndroidManifest.xml` — full merged manifest (INTERNET + foreground-service permissions + deep-link intent-filter + AgentService declaration)
- `app/src/main/java/app/pidroid/MainActivity.kt` — tao#1217 deep-link bypass
- `app/src/main/java/app/pidroid/AgentService.kt` — foreground service (Tasks 5a–5e)
- `app/src/main/java/app/pidroid/MainWebViewHolder.kt` — main WebView ref + service IPC routing
- `app/src/main/res/drawable/ic_agent_notification.xml` — notification icon

After `tauri android init` regenerates `gen/android/` from scratch, run `npm run android:sync-sources` (or trigger any `pre-android:*` hook) to restore the custom files before building.

Why not a Tauri plugin: Tauri's codegen stamps `TauriActivity`, `WryActivity`, and `Rust` into the app module under `package app.pidroid` — the generated file lives at `src-tauri/gen/android/app/src/main/java/app/pidroid/generated/TauriActivity.kt`. A library module (plugin) that referenced `TauriActivity` would depend on the app module, and the app module already depends on the plugin — a circular Gradle dependency. This is a structural constraint of Tauri's Android codegen. The shadow-dir pattern avoids this cleanly: all custom files compile as part of the app module alongside the generated sources. This constraint was confirmed empirically: a partial migration to a plugin module (commit `eca79e5`) broke the build and was reverted in `83d5833`.

Do NOT edit anything under `src-tauri/gen/` directly — those are either auto-generated or overwritten by the sync script.

**Foreground Service for background sessions (Phase 6 Tasks 5a–5d, complete).** `AgentService.kt` is a foreground Android Service that hosts the Pi agent worker in a hidden 1×1 WebView (Task 5b) so it survives the user backgrounding the app. The service is started by `MainActivity.onCreate()` and kept alive by the persistent notification (do not attempt to hide it). The Tauri IPC bridge (Task 5c, revised) routes service WebView IPC calls via **direct Rust dispatch**: `TauriIpcBridge.invoke()` calls the JNI function `serviceInvoke(callId, cmd, argsJson)` (implemented in `src-tauri/src/service_ipc.rs`), which dispatches via `webview.on_message(InvokeRequest)` on the "main" Wry WebView — no round-trip through the main Activity WebView's JS context. Results come back via `AgentService.onDirectIpcResult` (static JVM method) → `MainWebViewHolder.onServiceIpcResult` → `evaluateJavascript("window.__tauriServiceCallback(...)")`. This path requires only `SERVICE_APP_HANDLE` (set at Tauri startup) and `JVM_STORE` (captured at first JNI call) — both process-lifetime — so it survives main Activity destruction under memory pressure. The UI reconnects by polling `get_agent_service_status()` on mount (Task 5d).

**OPFS sync-handle priming.** `src/stubs/node-fs.ts` is OPFS-backed. Sync writes only work if a sync handle for the path is in the pool. Contract: `await initOPFSStub()` once at worker boot, then `await primeSyncHandle(pathParts)` **before** SessionManager creates a new file. Forgetting this throws "OPFS handle not primed."

**Deep-link handling (`pidroid://` scheme).** `tauri-plugin-deep-link` receives incoming `pidroid://` VIEW intents on Android (registered in `AndroidManifest.xml`). `src-tauri/src/deep_link.rs` sets up the handler in `.setup()`: it forwards each URI as a `pidroid://deep-link` Tauri event and also surfaces cold-start URIs (where the app is launched *by* a deep link). `src/lib/deep-link.ts` wraps the subscription with `subscribeDeepLink(handler)` and provides `parseDeepLinkUri(uri)` for extracting path/query from the URI. `App.tsx` subscribes at mount and also calls `getCurrentDeepLinks()` for the cold-start case. Fire a test URI with: `adb shell am start -W -a android.intent.action.VIEW -d "pidroid://test?hello=world" app.pidroid`. This is the prerequisite for OAuth (Phase 6 Task 7).

**Android WebView nested workers.** WebView 148 rejects any worker spawned from inside a worker (`ToolPool` runs inside the agent worker). The `onerror` fires immediately with all `ErrorEvent` fields undefined, before any tool-worker code runs. Blob: URL workarounds also fail for module workers and result in a `SyntaxError` for classic workers when the dev server returns HTML instead of a self-contained bundle. Fix: `ToolPool` delegates spawning to the main thread via the `__tauri` proxy (`worker-tauri-proxy.ts` → `worker-tauri-host.ts`). The main thread spawns the tool worker as a page-level Worker (which always succeeds), creates a `MessageChannel`, wires one port to the tool worker, and transfers the other to the agent worker. See `src/agent/tool-pool.ts` + `src/lib/worker-tauri-host.ts`.

**Foreground service permission UX wall.** `AgentService` uses `TYPE_APPLICATION_OVERLAY` (WindowManager) which requires `SYSTEM_ALERT_WINDOW`. Users must grant via Settings → Apps → pidroid → "Display over other apps". The app is intentionally not for general audiences. Android has tightened this permission in each major release (Android 10 / 12 / 14 added restrictions). Approximate stability horizon: ~3 years stable as-is, ~5 years before it may require rework. `AgentService` guards against missing permission at runtime (logs warning + skips WebView creation rather than crashing). For development: `adb shell appops set app.pidroid SYSTEM_ALERT_WINDOW allow`. See also `docs/setup/foreground-service.md`.

**CI emulator WebView sideload.** `.github/workflows/android.yml` downloads WebView 138.0.7204.67 from `android.googlesource.com/platform/external/chromium-webview` (branch `android16-qpr2-release`) because GH Actions emulator images ship a pre-JSPI WebView. The download is SHA-verified and cached. If Google ever removes or renames that branch, the CI workflow breaks — bump to a newer release branch when that happens.

**CI uses `default` AOSP target (not `google_apis_playstore`).** The AOSP WebView prebuilt is signed with the AOSP test key, not Google's production key — so it installs cleanly on the `default` image without signature conflicts. This means CI has no Google APIs / Play Services. The app has no GMS dependencies today, so this is fine. A future feature that pulls in GMS (Play Billing, Firebase, etc.) would silently fail to find those services on CI — plan for a separate `google_apis` emulator job at that point.

**WebDriver doesn't use tauri-driver.** The WebDriver test architecture is "connect to target": the Tauri app is launched with `WEBKIT_INSPECTOR_SERVER=<host>:<port>` and `TAURI_WEBVIEW_AUTOMATION=true`; WebKitWebDriver is started with `--target=<host>:<port>` and connects to the existing inspector session. `tauri-driver`'s "launch binary" path does not work because Tauri/Wry apps don't implement the `--automation` flag protocol that ChromeDriver/GeckoDriver expect. Local loop: `npm run test:webdriver:local` (uses Podman + Xvfb). CI workflow: `.github/workflows/webdriver.yml` (manual-trigger only — not gating PRs).

**OAuth provider strategy: Google only for now.** `src/oauth/registry.ts` is a generic provider registry so adding providers later is low effort. Anthropic OAuth was stated by the implementing agent to be unavailable to third-party tools as of March 2026 (cease-and-desist + blocked workspace tokens). **This claim is unverified** — fact-check before relying on it strategically or ruling out Anthropic as a future provider.

## Subagents: Android verification is mandatory for worker-side changes

If you modify any of these, you MUST run `npm run test:android:bash` (or full `npm run test:android` if you also touched non-bash Android specs) before reporting DONE:

- `src/agent/**` (agent worker, tool pool, WASI shim, bash tool env, fs syscall impls)
- `src/tool-worker/**`
- `src-tauri/src/**` (Rust commands, asset serving, fs_bridge)
- `src/lib/worker-tauri-host.ts` / `src/agent/worker-tauri-proxy.ts`

Unit tests are not sufficient because the JSPI bridge, WASM instantiation, MessagePort transfers, and Tauri-IPC plumbing only fully exercise on a real Android WebView. A green unit suite + red Android suite has happened multiple times in this project. Don't trust unit tests alone for worker-touching changes.

**Time budget:** `npm run test:android:bash` is ~90s (build APK delta + install + run bash spec only). `npm run test:android` is ~5min (all 5 Android spec files). Both are in your budget — do not skip to save tokens or time.

**If the emulator isn't running:** `$HOME/Android/Sdk/platform-tools/adb devices` checks; if empty, attempt to start the emulator via `emulator -list-avds` + `emulator -avd <name> -no-snapshot-load &` + `adb wait-for-device`. If you genuinely can't start one, REPORT BLOCKED — do not silently skip verification.

**Cycle budgets** (e.g., "3-cycle limit") mean *stop iterating after that many failed attempts*. They do NOT mean "skip Android if budget might be tight." Run at least once.

## Test coverage requirements for new features

Every new user-visible feature lands with three layers of test coverage. Unit tests alone are insufficient — we have a documented track record of bugs slipping past green unit suites because the integration surface (DOM, real wire protocol, real WebView, real WASI/JSPI) wasn't exercised.

**Three-layer policy:**

1. **Unit tests (vitest, Node env)** — pure logic, dispatch routers, type ladders, error mapping. Required for every new function/module with non-trivial behavior.

2. **Playwright E2E (real React + real Pi RPC + mocked Tauri)** — required for any feature with user-visible UI (a button, a dropdown, a chat message, a list item). Tests against the actual DOM. Lives in `tests/e2e/*.spec.ts`. The Tauri IPC layer is mocked via `tests/e2e/fixtures/tauri-mock.ts`; everything above (React, Pi RPC client, worker, OPFS) is real.

3. **Android emulator (vitest + CDP)** — required for any feature that depends on platform-specific behavior: WebView CSP, JSPI, WASI execution, MessagePort transfers, Tauri IPC's real Rust side, Android filesystem semantics. Lives in `tests/android/*.spec.ts`.

**When in doubt about #3:** ask "could the WebView's CSP, sandbox, or platform quirks affect this code?" If yes (extensions via `new Function`, WASM execution, fs paths, worker spawning, etc.), add an Android test. If the bug "extension load works in unit tests but fails on Android because CSP blocks indirect eval" or "the symlink fix works on glibc but ENOTDIR on bionic" would silently slip past, you needed an Android test.

**Phase planning:** every task in a phase plan should explicitly list which of the three layers it requires. The default is "all three." If only unit tests are needed (e.g., pure refactor of an internal helper), say so explicitly.

**Test seam pattern for OPFS-dependent UI tests:** UI tests often need to seed OPFS state (skills, extensions, sessions). Use `window.__pidroidTest` helpers (`src/test-seam.ts`) for this. If a helper doesn't exist, add it — don't rely on shell-out workarounds.

**Worker test-seam channel (parallel to Pi RPC).** OPFS writes from test code MUST be routed through the agent worker so they reach the correct origin's storage (on Android service mode the worker lives at `https://appassets.androidplatform.net/` while the main app is at `http://tauri.localhost/` — different OPFS partitions). The channel is intentionally NOT a Pi RPC command — adding test-only commands to `src/pi-rpc/types.ts` was rejected as production-protocol pollution. Instead: `window.__pidroidTest.writeOPFS`/`clearOPFS` call `PiRpcClient._sendWorkerTestMessage()`, which posts `{__pidroidWorkerTest: true, seq, op, ...}` envelopes through the same transport (MessagePort in-process, `agent_send`/`agent_recv` Tauri IPC in service mode). Both worker and client short-circuit these messages before Pi RPC dispatch via the `__pidroidWorkerTest` marker. The whole mechanism is gated by `PIDROID_TEST_SEAM=1` at build time; the worker handler is tree-shaken out of production. If you add a third sub-protocol, follow the same marker-tagged pattern (e.g., `__pidroid<Name>: true`) rather than touching Pi RPC types.

**Real wire vs synthetic event for UI tests:** when testing UI that responds to Pi RPC events, prefer triggering the **real** worker-emitted event (by causing the underlying condition — e.g., write a malformed extension to OPFS). Only use the synthetic event injection (`__pidroidTest.fire*`) for the UI rendering branch where the wire path is already covered by another test.

## Architecture

**Two-process model inside the WebView:** UI on the main thread, `pi-coding-agent`'s `AgentSessionRuntime` in a Web Worker, connected by a typed `MessageChannel`-style protocol.

- **Pi RPC** (`src/pi-rpc/`): protocol contract in `types.ts` (commands → responses + streamed events). UI client `client.ts`; worker server `src/agent/pi-rpc-server.ts`.
- **Agent Worker** (`src/agent/worker.ts`): constructs `SessionManager.create(VIRTUAL_CWD)` → `createAgentSessionRuntime(factory, …)`. Services include `createStrongholdAuthStorage`, `ModelRegistry.create(authStorage, "/models.json")` (reads bundled models.json cached into OPFS), `SettingsManager.inMemory()`, `NullResourceLoader`. Tool defs from pi-coding-agent are wrapped by `gateToolDef` (UX-only approval prompt) and given `ExecutionEnvAdapter`'s Operations (`readOps`, `writeOps`, `editOps`, `grepOps`, `findOps`, `lsOps`, `bashOps`).
- **VIRTUAL_CWD = "/"** (`src/agent/execution-env-adapter.ts`). pi-coding-agent resolves relative→absolute paths inside the worker; the adapter strips the leading "/" and Tauri's `fs_bridge` prepends the real sandbox root (`app_data_dir`).
- **Node.js stubs** (`src/stubs/`): `pi-coding-agent` and its deps are Node-only. `vite.config.ts` aliases `node:fs`, `node:path` (→ `path-browserify`), `node:os`, `node:crypto`, `node:events` (→ `eventemitter3`), `node:buffer` (→ `buffer`), `proper-lockfile`, `undici`, `jiti`, `@earendil-works/pi-tui`, etc. Subpath stubs must appear before their parents in the alias list.

**Security boundary lives in Rust** — JS-level gating (`permission-gate` extension, `gateToolDef`) is UX only.

- `src-tauri/src/fs_bridge.rs`: sandboxed FS under `app_data_dir`. Rejects `..` and any post-canonicalize escape. Dangerous scopes (writes to extensions dir, approvals ledger, Stronghold, etc.) require an `approval_policy` token.
- `src-tauri/src/approval_policy.rs`: token-based `request → grant → check` for dangerous actions. `auto_grant("write_export", "exports")` is set in `lib.rs` so user-initiated exports don't prompt.
- `src-tauri/src/llm_request.rs`: provider URL allowlist (`anthropic`, `openai`, `google`, `mistral`, `groq`, `openrouter`, `deepseek`), streams via Tauri `Channel`. CSP `connect-src 'none'` — JS cannot reach the network directly.
- `tauri-plugin-stronghold` with `argon2(salt_path)`. Salt at `<app_data>/.vault-salt` (Android: `/data/data/app.pidroid/files/.vault-salt`), created with 32 random bytes on first run.

**Session storage:** JSONL session files at OPFS path `home/user/.pi/agent/sessions/<safe-cwd>/<file>`. `safe-cwd` is `--<cwd-with-slashes-as-dashes>--`. Worker boot runs a best-effort prune sweep that removes OPFS files not in `SessionManager.list(VIRTUAL_CWD)`.

**`export_session_jsonl`** materializes JSONL to `app_data_dir` via `fs_copy_in` (the OPFS file is copied out to a Rust-visible path so users can share it).

## Test infrastructure

- **`vitest.config.ts`** (default): merges the Vite config (so Node stubs apply), node env, `tests/**/*.test.ts`. Use for everything except emulator and browser E2E.
- **`vitest.android.config.ts`**: `tests/android/**/*.spec.ts`. `fileParallelism: false` (specs drive the device lifecycle — force-stop + clear data — and would race). `tests/android/global-setup.ts` spawns Vite with `PIDROID_E2E=1` and runs `adb reverse tcp:1420 → 1420` so the emulator's WebView can reach the host's dev server. The debug APK is used because Wry only enables WebView CDP in debug builds.
- **`playwright.config.ts`**: real stack with Tauri IPC mock from `tests/e2e/fixtures/tauri-mock.ts`, injected via `page.addInitScript` (see `tests/e2e/fixtures/setup.ts`). `workers: 1` because OPFS quotas are per-origin.

## Conventions

- TS strict mode; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` are on — unused imports/params break the build.
- Pi RPC protocol types in `src/pi-rpc/types.ts` are kept structural (no hard imports from `pi-coding-agent` or `pi-agent-core` in that file) so the wire protocol can evolve independently.
- For ongoing design context (decisions, specs, phase plans), see `docs/superpowers/{decisions,plans,specs}/`.
