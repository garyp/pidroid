# PiDroid Test Infrastructure

Three test layers, each testing a different boundary.

## Layers

### Unit tests (`tests/*.test.ts`)

Tests pure TypeScript modules in a Node.js environment via Vitest.

**What they test:** individual modules — Pi RPC protocol logic, agent session
guards, auth storage, OPFS stubs, LLM fetch mock, etc.

**What they mock:** Stronghold (`FakeStore`), OPFS (in-memory sync stub),
Worker MessagePort (`InMemoryChannel`).

**When to add a test here:** when the behaviour under test lives entirely in
TypeScript with no browser or Tauri dependency. This is the fastest layer; aim
for it first.

**How to run:**
```sh
npm test          # single run
npm run test:watch  # watch mode
```

---

### E2E tests (`tests/e2e/`)

Tests the full React/Worker stack in a real Chromium browser via Playwright.

**What they test:** the end-to-end user flow — UI renders, agent worker boots,
Pi RPC handshake, streaming responses via mock LLM, session navigation.

**What they mock:** Tauri IPC (`tauri-mock.ts` — in-memory Stronghold, path,
approval plugins), LLM transport (Vite alias `PIDROID_MOCK_LLM=1`). Real OPFS,
React render, Worker, and Pi RPC channel are all live.

**When to add a test here:** when the behaviour spans the main thread → worker
boundary, or requires a real browser DOM (session navigation, approval UI, etc).

**How to run:**
```sh
npm run test:e2e           # headless Chromium
npm run test:e2e:ui        # Playwright UI mode
```

---

### Android tests (`tests/android/`)

Tests the full APK on a connected Android emulator via ADB + WebView CDP.

**What they test:** Android-specific regressions — Wry WebView quirks, worker
Tauri-IPC proxy, OPFS persistence across activity restart, Stronghold vault
file persistence.

**What they mock:** nothing at the Vite/worker level. The dev server runs with
`PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1` so the LLM never hits the real API,
but everything else (Tauri IPC, Stronghold, OPFS, the real APK) is live.

**When to add a test here:** when the failure mode only manifests on a real
Android WebView — e.g. Worker globals, WebView-specific APIs, or cross-restart
storage.

**How to run (requires an emulator):**
```sh
# Build + install + run in one step:
npm run test:android

# Or in steps:
npm run test:android:build     # build the debug APK
npm run test:android:install   # adb install
npx vitest run --config vitest.android.config.ts
```

Requires `adb devices` to list at least one running device/emulator.
