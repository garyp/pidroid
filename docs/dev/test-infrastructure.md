# Test Infrastructure

How PiDroid's test suite is structured and why it has three layers. Read this before adding tests for a new feature or debugging a test that passes locally but fails on device.

**Related docs:** `docs/dev/ci-cd.md` (which layer runs when), `docs/architecture/foreground-service.md` (foreground-service spec nuances).

---

## The Three-Layer Policy

Every user-visible feature ships with three test layers. Unit tests alone are insufficient: this project has a documented track record of bugs that pass the full unit suite but fail on Android because of WebView CSP, WASM instantiation, or Android filesystem behaviour.

| Layer | Runner | When required | Lives in |
|---|---|---|---|
| Unit | vitest (Node) | Any non-trivial logic | `tests/**/*.test.ts` |
| Playwright E2E | Playwright + Chromium | Any user-visible UI | `tests/e2e/*.spec.ts` |
| Android emulator | vitest + CDP | Any platform-specific behaviour | `tests/android/*.spec.ts` |

**When in doubt about the Android layer:** ask "could the WebView's CSP, sandbox, or platform quirks affect this code?" If yes, add an Android spec. Examples of things that slip past green unit suites: extensions blocked by CSP's restriction on `new Function`, QuickJS WASM instantiation on the real WebView, symlink-based path escapes on bionic libc, MessagePort transfers across worker boundaries.

---

## Common bug shapes

Four classes of bug have shipped despite green unit + E2E suites. Each maps to a specific test pattern. When planning a task that touches wire types, persisted state, save handlers, or worker-side state, **include the matching pattern in the task spec**.

### Wire-shape mismatches

**The bug.** A UI component declares a TypeScript interface for a Pi RPC payload. The Pi RPC server passes through an upstream value without transformation. Upstream's shape doesn't match the declared interface. TypeScript can't catch it because both sides of the wire are checked against PiDroid's local declaration — not against upstream's actual shape.

**Real example.** May 2026: `SessionStats` in `src/pi-rpc/types.ts` declared fields like `model`, `thinkingLevel`, `tokenCount`, `contextPct`. Upstream's `AgentSession.getSessionStats()` returns a completely different shape (`tokens: { input, output, ... }, cost, contextUsage?`). The handler did `return ackResult(currentSession.getSessionStats())` — no mapper. The Footer rendered `/  %  undefined [undefined]` in production. Both unit tests and E2E passed because the Footer test built its own `baseStats` literal matching PiDroid's declaration.

**The pattern.** For any Pi RPC handler that returns a wire type distinct from the upstream return value:

1. Build a fixture from a real upstream value (call upstream against a fake/in-memory session).
2. Run it through the handler.
3. Assert every field PiDroid's wire type declares is present and well-typed.

```typescript
// tests/pi-rpc-session-stats-wire.test.ts (sketch)
const realStats = realSession.getSessionStats(); // upstream shape
const wireStats = handleGetSessionStats(realSession); // PiDroid handler
expect(wireStats).toMatchObject({
  tokenCount: expect.any(Number),
  contextPct: expect.any(Number),
  model: expect.any(String),
  thinkingLevel: expect.any(String),
  // ...
});
```

**Now mostly prevented by the "Type composition with upstream" convention** (next section). Where structural mirroring is unavoidable, the explicit mapper must be the only producer; tests anchor to it.

### Persistence cycle gaps

**The bug.** A setting saves to storage successfully. The worker boot logic doesn't read it back — it uses a hardcoded fallback. Per-session unit tests don't catch this because they boot the worker once and verify within that session.

**Real example.** May 2026: `src/agent/worker.ts:95` had `const defaultModel = getModel("anthropic", "claude-haiku-4-5")`. The factory used this hardcoded value at line 634 for every session creation. Users who saved `claude-sonnet-4-6` in Settings still got haiku for every new session. The setting WAS in OPFS — nobody read it at boot.

**The pattern.** For any feature that persists state:

1. Set up the state (write via the production save path).
2. Restart the worker (or simulate boot from existing storage — typically via `am force-stop` in `tests/android/`, or by spinning up a fresh worker in vitest with the same OPFS root).
3. Read the state via the production read path.
4. Verify it round-tripped.

Where to put it: `tests/android/<feature>.spec.ts` is the canonical home because Android specs already drive force-stop cycles. For OPFS-only flows, vitest with a per-test OPFS root is also workable.

### Re-apply path gaps

**The bug.** A save handler is gated on change-detection: `if (newValue !== originalValue) doSave()`. The gate is correct for the first save, but breaks subsequent re-saves where the user is re-applying a previously-loaded value. Unit tests verify "change then save" but miss "load then save without changes."

**Real example.** May 2026: `SettingsView.handleSave` only sent `set_model` if `activeModelId !== originalModelId`. After loading existing settings, `originalModelId = saved value`. Tapping Save again did nothing — so even if a hypothetical Bug 2 fix existed, the in-session set_model never fired for unchanged values.

**The pattern.** Whenever you write a "Save after change" test, write a sibling "Save with no change" test. Both should produce the expected behaviour. **Better still:** don't gate Save handlers on equality. If the RPC is cheap, send unconditionally; idempotency is your friend.

```typescript
// In settings-view.test.tsx
it("Save fires set_model after user changes the model", async () => { /* ... */ });
it("Save fires set_model even when user re-applies the loaded model", async () => {
  // Load existing settings, immediately tap Save, assert set_model was called
});
```

### Worker-restart gaps

**The bug.** State that should survive the worker restarting (sessions, settings, credentials, custom approvals) doesn't, because the worker's boot logic doesn't resume — it creates fresh.

**Real example.** May 2026: PiDroid called `SessionManager.create(VIRTUAL_CWD)` on every worker boot. Upstream offered `SessionManager.continueRecent(cwd)` ("continue the most recent session, or create new if none") — exactly what was needed. The OPFS prune sweep was preserving session JSONLs correctly; nothing read them on restart. User reported "every time I switch back to the app my message history is cleared."

**The pattern.** Tests should cover:

1. Set up some state via the production path.
2. Force-stop the app (`am force-stop com.garyp.pidroid` in Android specs; equivalent worker restart in unit tests).
3. Reopen the app.
4. Verify the state is what was set up.

The Android `bootApp()` helper in `tests/android/helpers/` already does force-stop + restart. Specs can drive multiple `bootApp()` cycles within one test for resume verification.

```typescript
// tests/android/session-resume.spec.ts (sketch)
it("session messages persist across app force-stop", async () => {
  await bootApp();
  await sendPrompt("hello");
  // ... wait for assistant reply ...
  await forceStop();
  await bootApp();
  // Assert the prior session is resumed and the messages are visible
});
```

### When in doubt: add an Android integration test

The device-boot harness (`bootApp()` + logcat boot-marker wait) is well-trodden; the session-resume and settings-resume tests model on it. The Android suite's `fileParallelism: false` makes force-stop / boot cycles safe to drive directly from the spec.

---

## Type composition with upstream

Pi (`@earendil-works/pi-coding-agent`, `pi-agent-core`, `pi-ai`) is **pinned to a specific version** in `package.json`. Upgrades are conscious choices (see `docs/superpowers/audit/2026-05-21-pi-0.75.4-upgrade.md` for the upgrade pattern). We want compile-time errors when upstream renames a field, not silent wire-shape drift.

When a Pi RPC type would be structurally identical to an upstream type, **import the upstream type directly**. Don't redeclare it. The May 2026 SessionStats incident (see "Wire-shape mismatches" above) was a parallel re-declaration that TypeScript couldn't keep aligned.

Three patterns are allowed in `src/pi-rpc/types.ts`:

1. **Direct import.** Use the upstream type as-is.
   ```typescript
   import type { ImageContent } from "@earendil-works/pi-ai";
   export interface PromptCommand {
     type: "prompt";
     id: string;
     message: string;
     images?: ImageContent[];
   }
   ```

2. **Compose.** Include the upstream type as a nested field; add PiDroid-specific fields alongside.
   ```typescript
   import type { SessionStats as UpstreamStats } from "@earendil-works/pi-coding-agent";
   export interface SessionStats {
     upstream: UpstreamStats;
     cwd: string;
     contextPct: number;       // PiDroid-computed
     model: string;            // from currentSession.model.name
     thinkingLevel: ThinkingLevel;
     sessionName?: string;
   }
   ```

3. **Map.** Declare a separate type with an explicit named mapper. **The mapper must be the only producer of the wire type.** No Pi RPC handler should ever return raw upstream values typed as the wire shape.
   ```typescript
   export interface WireSessionStats { /* PiDroid's flattened shape */ }
   export function toWireSessionStats(u: UpstreamStats, session: AgentSession): WireSessionStats { /* ... */ }
   // Handler:
   case "get_session_stats":
     return ackResult(toWireSessionStats(currentSession.getSessionStats(), currentSession));
   ```

**Choose patterns by need.** Most cases are #1 (direct import). #2 (compose) is for adding PiDroid-specific fields without losing the upstream shape. #3 (map) is for flattening, renaming, or intentional shape changes. Don't reach for #2 or #3 unless there's a real reason.

**Where the protocol-stability rule used to live.** Previous AGENTS.md said "Pi RPC protocol types are kept structural (no hard imports from `pi-coding-agent` in that file) so the wire protocol can evolve independently." That stability promise wasn't paying off — we're not running mixed-version deployments. It was costing us silent drift bugs. The current convention (above) reverses that prohibition.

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

## Journey Tests (`tests/e2e/*-journey.spec.ts`)

A *journey test* is a Playwright E2E spec that simulates a complete user workflow spanning two or more tabs or feature areas. Unlike per-feature specs that test one tab in isolation, a journey test mirrors what a real user actually does: open the app, chat, navigate to Settings, change a model, return to Chat, verify everything is still correct.

**Required when** a user-visible task involves any of these:
- Navigating between two or more tabs
- A setting in one tab is expected to affect another tab's behaviour
- State that must survive a component unmount/remount (tab switching, page reload)
- An interaction sequence that spans multiple features (e.g., create session → rename it → chat in it)

**Place journey specs** in `tests/e2e/<feature>-journey.spec.ts`. They may share helpers and fixtures with per-feature specs; use `waitForWorkerBoot` and mock LLM as usual.

**Write journey tests before implementing the feature.** The journey spec is the acceptance criterion for cross-feature tasks. A feature is not complete until its journey spec passes.

**Journey tests complement, not replace, per-feature specs.** Keep the per-feature spec for testing the feature in isolation; add the journey spec to verify the integration.

---

## Android Emulator Tests (`tests/android/*.spec.ts`)

The Android suite runs against a real APK on a real (or CI-emulated) Android device. This layer exercises what can't be unit-tested: WASM instantiation on the real WebView, MessagePort transfers, Tauri IPC over the real Rust/JNI path, Android filesystem semantics.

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

### Device boot harness (`bootApp()`)

Specs that need a fully-booted app (e.g. `tests/android/javascript.spec.ts`) call a local `bootApp()` which:
1. Force-stops the app and clears data.
2. Denies `SYSTEM_ALERT_WINDOW` (forces the in-process worker path; the service relay doesn't yet handle all Pi RPC commands end-to-end).
3. Starts the app and waits for the CDP port.
4. Waits up to 90 s for `AGENT_WORKER_BOOT_MARKER` in logcat (the 90 s budget accounts for the 15 s service-mode timeout App.tsx waits before falling back to the in-process worker).

### Pre-Existing Failure Modes

**CDP socket timeout after app boot.** WebView 148 on cold CI emulators can briefly drop the forwarded port right after boot. `evaluateInTarget` retries with ECONNREFUSED detection and re-runs `forwardWebViewCdp()` on each retry. If you see intermittent ECONNREFUSED failures in specs, increase the retry count or add a `waitFor` before the first `evaluateInTarget` call.

**`removeAllForwards` is safe because `fileParallelism: false`.** `forwardWebViewCdp` calls `removeAllForwards` at the start to avoid accumulating `adb forward` entries. This is only correct because specs run sequentially. Do not change `fileParallelism` without auditing all CDP forward usage.

---

## Desktop End-to-End Suite (`tests/desktop/*.spec.ts`)

A fourth, **optional** layer, added for the llama.cpp runtime: the real Tauri
desktop binary, driven through WebDriver, against the **real llama.cpp engine
over the real Tauri IPC bridge**. It is the only suite that does that without
an Android device.

```bash
npm run test:desktop              # cargo build --bin pidroid, then xvfb-run -a vitest
# or, with a binary and a display already:
npm run test:desktop:build
xvfb-run -a npm run test:desktop:run
```

Deliberately **not** part of `npm test` or `npm run test:e2e`: it needs a built
binary, an X display, and a ~532 MB GGUF on disk.

Prerequisites on Linux: `apt install webkit2gtk-driver xvfb` and
`cargo install tauri-driver --locked`. The model is downloaded on first run
into `~/.cache/pidroid-test-models` (the same cache `tests/android/global-setup.ts`
uses) and verified against `src/local-llm/catalog-data.json`'s pinned sha256.

**Why WebDriver and not Playwright.** Tauri on Linux renders in WebKitGTK,
which exposes no CDP endpoint, so Playwright cannot attach to a Tauri window
at all — that is why `tests/e2e/` runs plain Vite in Chromium against a mocked
Tauri IPC bridge. The sanctioned route is `tauri-driver` (rewrites
`tauri:options` capabilities into `webkitgtk:browserOptions`, launches the app
with `TAURI_WEBVIEW_AUTOMATION=true`) in front of the system
`WebKitWebDriver`. `tests/desktop/helpers/webdriver.ts` is a small hand-rolled
W3C client over `fetch` — the suite adds **zero npm dependencies**.

**Frontend serving.** A debug `cargo build` produces a *dev-mode* binary (the
`custom-protocol` feature that embeds `frontendDist` is a release concern), so
it loads `tauri.conf.json`'s `devUrl`. `tests/desktop/global-setup.ts` spawns a
Vite dev server on 1420, the same shape as the Android suite — but **without**
`PIDROID_MOCK_LLM` and **without** `PIDROID_E2E`, because this suite exists to
drive the real engine against the real shipping catalog.

**Isolation.** Every run gets a fresh `HOME`/`XDG_*`, which relocates both
Tauri's `app_data_dir()` (hence the file-downloader's downloads root, hence the
model slot) and WebKitGTK's own storage.

### Known limitation: the UI and agent worker cannot run on WebKitGTK

This suite drives *page context → real Tauri IPC → real engine*. It cannot
drive the React UI or the agent worker: WebKitGTK 2.52 ships `StorageAPI`,
`FileSystem`, `FileSystemWritableStream` and `AccessHandle` **disabled by
default**, so `navigator.storage` is `undefined`, `src/agent/opfs-fs-root.ts`'s
`isOpfsEnv` is false, and `main.tsx`'s import graph dies at module scope on
"OPFS not available in this environment" before React mounts. Force-enabling
all four (not possible through wry/tauri anyway) still leaves
`createSyncAccessHandle()` throwing `NotSupportedError: Backend does not
support this operation`. The same limitation means **`npm run tauri dev`
cannot render the app on Linux**. Full evidence, including how it was
measured, is in [`tests/desktop/README.md`](../../tests/desktop/README.md).

The UI→worker leg of the local-model path therefore stays Android-emulator-only.
