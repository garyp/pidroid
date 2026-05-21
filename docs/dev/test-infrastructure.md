# Test Infrastructure

How PiDroid's test suite is structured and why it has three layers. Read this before adding tests for a new feature or debugging a test that passes locally but fails on device.

**Related docs:** `docs/dev/ci-cd.md` (which layer runs when), `docs/architecture/foreground-service.md` (foreground-service spec nuances).

---

## The Three-Layer Policy

Every user-visible feature ships with three test layers. Unit tests alone are insufficient: this project has a documented track record of bugs that pass the full unit suite but fail on Android because of WebView CSP, JSPI, WASM instantiation, or Android filesystem behaviour.

| Layer | Runner | When required | Lives in |
|---|---|---|---|
| Unit | vitest (Node) | Any non-trivial logic | `tests/**/*.test.ts` |
| Playwright E2E | Playwright + Chromium | Any user-visible UI | `tests/e2e/*.spec.ts` |
| Android emulator | vitest + CDP | Any platform-specific behaviour | `tests/android/*.spec.ts` |

**When in doubt about the Android layer:** ask "could the WebView's CSP, sandbox, or platform quirks affect this code?" If yes, add an Android spec. Examples of things that slip past green unit suites: extensions blocked by CSP's restriction on `new Function`, WASM execution via JSPI, symlink-based path escapes on bionic libc, MessagePort transfers across worker boundaries.

---

## Unit Tests (`tests/**/*.test.ts`)

- Runner: `npm test` (vitest, Node environment).
- Config: `vitest.config.ts` — merges the Vite config so Node stubs (node:fs → OPFS, etc.) apply.
- Coverage target: pure logic, dispatch routers, type ladders, error mapping, Rust unit tests (`cargo test`).
- Parallelism: default (file-parallel, vitest default).

Run a single file: `npx vitest run tests/<name>.test.ts`
Run by name: `npx vitest -t "<pattern>"`

---

## Playwright E2E Tests (`tests/e2e/*.spec.ts`)

The E2E suite runs against the real React + Pi RPC + worker + OPFS stack. Tauri IPC is mocked via `tests/e2e/fixtures/tauri-mock.ts`, injected as an `addInitScript` in `tests/e2e/fixtures/setup.ts`.

**What is real vs mocked:**
- Real: React DOM, Pi RPC client/server, agent worker (in a real Web Worker), OPFS (via the browser's native OPFS API in Chromium).
- Mocked: Tauri IPC layer (`window.__TAURI_INTERNALS__`), replaced with stubs that simulate Stronghold, fs_bridge, llm_request, etc.

**Test seam flags** (set by `playwright.config.ts`):
- `PIDROID_MOCK_LLM=1`: swaps `./llm-fetch` in the worker for `src/stubs/llm-fetch-mock.ts` (canned SSE responses).
- `PIDROID_TEST_SEAM=1`: exposes `window.__pidroidTest` helpers (set/get/removeCredential, OPFS seed helpers).

`workers: 1` in `playwright.config.ts` because OPFS quotas are per-origin — parallel test files would share OPFS state.

**OPFS seeding pattern:** UI tests that need pre-existing OPFS state (sessions, extensions, skills) use `window.__pidroidTest` helpers from `src/test-seam.ts`. If a helper doesn't exist, add it rather than relying on shell-out workarounds.

---

## Android Emulator Tests (`tests/android/*.spec.ts`)

The Android suite runs against a real APK on a real (or CI-emulated) Android device. This layer exercises what can't be unit-tested: JSPI, WASM instantiation on real WebView, MessagePort transfers, Tauri IPC over the real Rust/JNI path, Android filesystem semantics.

### Global Setup

`tests/android/global-setup.ts` runs once before the suite:
1. Spawns a Vite dev server (`PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1`) on port 1420.
2. Runs `adb reverse tcp:1420 tcp:1420` so the emulator's WebView can reach the host's Vite server.
3. Sets `SYSTEM_ALERT_WINDOW = deny` via `appops` so all specs start in in-process-worker mode (the service relay path doesn't yet support all Pi RPC commands end-to-end).

`fileParallelism: false` in `vitest.android.config.ts` — specs drive device lifecycle (`force-stop` + `pm clear`) and would race if run in parallel.

### CDP Connection

The harness connects to the Android WebView via Chrome DevTools Protocol (CDP). `forwardWebViewCdp()` in `tests/android/helpers/emulator.ts`:
1. Calls `removeAllForwards()` to clear stale `adb forward` entries from previous calls.
2. Reads `/proc/net/unix` to find `@webview_devtools_remote_<pid>` sockets.
3. For each socket, forwards it to a random `localhost` port and fetches `/json/list`.
4. Returns the port whose page target is **not** served from `appassets.androidplatform.net` (that's the service WebView). The main app WebView serves from `tauri.localhost` (release) or `localhost:1420` (debug/test).

Since Phase 6 Task 5b, the app hosts two WebViews in the same process — both appear in `/json/list`. The filtering step is essential.

`evaluateInTarget(port, targetType, expression)` selects the correct CDP target and runs `Runtime.evaluate` with `awaitPromise: true`. It retries on `ECONNREFUSED` with exponential backoff (1 s → 2 s → 4 s, up to 4 attempts) and re-runs `forwardWebViewCdp()` on retry, because WebView 148 on cold CI emulators can briefly drop the forwarded port after app boot.

### Worker Test-Seam Channel

`window.__pidroidWorkerTest` is a parallel channel to Pi RPC for test-only operations that must run inside the agent worker (e.g., seeding OPFS state before a spec). Wire format:

```
main → worker : { __pidroidWorkerTest: true, seq: number, op: ... }
worker → main : { __pidroidWorkerTest: true, seq: number, ok: boolean, error?: string }
```

The `__pidroidWorkerTest: true` sentinel routes messages past the Pi RPC dispatcher in both `src/agent/worker.ts` and `src/pi-rpc/client.ts`. Types are defined in `src/agent/worker-test-types.ts` and imported by both sides so TypeScript catches disagreements at compile time.

This channel exists only when `PIDROID_TEST_SEAM=1`.

### AGENT_WORKER_BOOT_MARKER

`AGENT_WORKER_BOOT_MARKER` in `tests/android/helpers/emulator.ts` is the log string `"[pidroid] agent worker started (Phase 4a"` — a substring of the console.log emitted by `src/agent/worker.ts` at the end of a successful boot. Specs that need to wait for the worker to be ready poll logcat for this marker.

The constant is typed explicitly and used in multiple spec files so a rename of the log line in `worker.ts` surfaces as a compile-time failure here rather than silently breaking all logcat polls. If you change the log line in `worker.ts`, update this constant too.

### Bash Spec JSPI Verification

`tests/android/bash.spec.ts` verifies that `wash.wasm` loads successfully (JSPI available) and that bash commands execute end-to-end on the real WebView. Each test calls `bootApp()` which:
1. Force-stops the app and clears data.
2. Denies `SYSTEM_ALERT_WINDOW` (forces in-process worker path; the service relay doesn't yet handle bash end-to-end).
3. Starts the app and waits for the CDP port.
4. Waits up to 90 s for `AGENT_WORKER_BOOT_MARKER` in logcat (the 90 s budget accounts for the 15 s service-mode timeout App.tsx waits before falling back to in-process worker).

The `(diagnostic)` test (Test 11) is skipped by default and enabled by `PIDROID_BASH_DIAGNOSTIC=1`. It collects all WASI `NOTSUP` syscalls from logcat — useful for identifying which syscalls remain unimplemented after a WASI work session.

### Pre-Existing Failure Modes

**CDP socket timeout after app boot.** WebView 148 on cold CI emulators can briefly drop the forwarded port right after boot. `evaluateInTarget` retries with ECONNREFUSED detection and re-runs `forwardWebViewCdp()` on each retry. If you see intermittent ECONNREFUSED failures in specs, increase the retry count or add a `waitFor` before the first `evaluateInTarget` call.

**`removeAllForwards` is safe because `fileParallelism: false`.** `forwardWebViewCdp` calls `removeAllForwards` at the start to avoid accumulating `adb forward` entries. This is only correct because specs run sequentially. Do not change `fileParallelism` without auditing all CDP forward usage.

---

## WebDriver Tests (`tests/webdriver/*.spec.ts`)

A fourth, rarely-run layer. Uses WebKitWebDriver + WDIO to exercise real Tauri desktop IPC without any mocking. Manual trigger only. See `docs/dev/webdriver-tests.md` for full details.
