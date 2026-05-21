# Performance Baseline — May 2026

## Device

| Field | Value |
|---|---|
| Device | `sdk_gphone64_x86_64` (Google Pixel emulator, emulator-5554) |
| Android version | 16 (API 36) |
| Measurement date | 2026-05-19 |
| Build | Debug APK (PIDROID\_MOCK\_LLM=1, PIDROID\_TEST\_SEAM=1), Vite dev server on port 1420 |

## Methodology

All timings are `performance.now()` values recorded inside the WebView (ms since the page's time origin).
Two cold boots were performed; values below are from the **second run** (first warms the JIT / OS caches).
The emulator Vite dev server was already warm from the bash smoke test run immediately prior.

**Measurement points:**

- **reactRenderStart** — recorded in `main.tsx` immediately before `ReactDOM.createRoot().render()`
- **firstPaint** — recorded in a `requestAnimationFrame` callback registered right after `.render()` (fires after the browser's first paint frame is scheduled)
- **workerReady** — recorded in `App.tsx` on the first `session_switched` event from `PiRpcClient`, which is the first observable signal that the agent worker has completed its full boot sequence (OPFS init, SessionManager, WASM loads, etc.)
- **bash echo hello** — `performance.now()` delta around `window.__pidroidTest.sendBash('echo hello')` measured via CDP from the host machine; includes round-trip through Pi RPC, wash.wasm WASI execution, and coreutils.wasm spawn for `echo`
- **scroll longtasks** — `PerformanceObserver({ type: 'longtask' })` active during a synthetic scroll of a fixed-height list of 100 / 1000 DOM elements (not real agent messages — see notes)
- **workerBootBreakdown** — worker-side `performance.now()` deltas around each init phase, posted to the main thread as a `worker_boot_breakdown` Pi RPC event and stored in `window.__pidroidPerfTimings.workerBootBreakdown`

## Phase 1 Baseline Results (commit `b80f81a`, before Task 8)

| Metric | Measured | Target | Status |
|---|---|---|---|
| Cold launch → reactRenderStart | 160 ms | — | baseline |
| Cold launch → firstPaint | 168 ms | < 1500 ms | PASS |
| Cold launch → workerReady | 4078 ms | < 3000 ms | **MISS** |
| bash `echo hello` end-to-end | 55 ms | < 300 ms | PASS |
| bash `echo hello` exit code | 0 | 0 | PASS |
| 100-msg scroll longtasks | 0 | 0 | PASS |
| 1000-msg scroll longtasks | 0 | 0 | PASS |

## Task 8 Results — After Optimization (2026-05-19)

### Optimization applied: parallel WASM compile in `BashToolEnv.initialize()`

**Before:** `BashToolEnv.initialize()` fetched and compiled 5 WASM modules serially (wash.wasm, coreutils.wasm, findutils.wasm, diffutils.wasm, ripgrep.wasm). Total cost = sum of all individual fetch+compile durations.

**After:** All 5 modules fetched and compiled concurrently via `Promise.allSettled()`. Total cost ≈ max(individual fetch+compile), because the Tauri IPC fetches and `WebAssembly.compile()` calls run in parallel.

**Second optimization: defer OPFS prune sweep** — moved from blocking the `init()` critical path to `queueMicrotask()`, so it runs after worker_ready is emitted.

### Measurement caveat: worker-internal clock vs. user-observable cold-launch time

The `workerReady` timing below is from `worker.totalMs` — the worker's **internal** clock (elapsed since the worker's own time origin). It does **not** include page load, worker construction, or the Pi RPC `session_switched` handshake overhead visible to the user.

The page-level `performance.now()` at `session_switched` (user-observable cold launch → ready) adds approximately **100–150 ms** on top of the worker-internal total. This means the true user-observable value is approximately **~2965–3015 ms** — right at the 3000 ms boundary, not comfortably inside it.

### Post-optimization measurements (from logcat, 2 cold boots):

| Metric | Measured | Target | Status | Note |
|---|---|---|---|---|
| Cold launch → workerReady (worker clock) | ~2865 ms (avg of 2879, 2851) | < 3000 ms | **PASS** | Worker-internal clock only — see caveat above |
| Cold launch → workerReady (user-observable, estimated) | ~2965–3015 ms | < 3000 ms | **BORDERLINE** | Adds ~100–150 ms page-load + RPC handshake overhead |
| bash `echo hello` end-to-end | 55 ms | < 300 ms | PASS | |
| bash `echo hello` exit code | 0 | 0 | PASS | |

### Worker boot breakdown (post-optimization):

| Phase | Duration (run 1) | Duration (run 2) |
|---|---|---|
| navigator.storage.persist() | 2 ms | 3 ms |
| OPFS init (initOPFSStub) | 14 ms | 9 ms |
| models.json prime + write | 4 ms | 4 ms |
| **BashToolEnv.initialize (WASM fetch+compile, parallel)** | **2643 ms** | **2620 ms** |
| StrongholdAuthStorage.create | 206 ms | 205 ms |
| Settings handles prime | 3 ms | 3 ms |
| OPFSResourceLoader.loadExtensionsAsync | 0 ms | 0 ms |
| SessionManager.create + prime | 4 ms | 4 ms |
| createAgentSessionRuntime | 3 ms | 3 ms |
| createPiRpcServer (final wiring) | 0 ms | 0 ms |
| **Total (worker init)** | **2879 ms** | **2851 ms** |

### Analysis

WASM fetch+compile dominates at **~2630 ms** (92% of total). This is the parallel cost — the old serial cost would have been ~3900 ms just for the WASM step alone (consistent with the 4078 ms baseline). The parallel optimization cut roughly 1200 ms.

Stronghold auth storage init is the second contributor at **~205 ms**. This is cold Argon2 KDF derivation (generating the vault key from the salt file). It's difficult to eliminate without weakening security.

### Follow-up candidates

1. **WASM module caching in OPFS / IndexedDB** — `WebAssembly.Module` instances can be stored via `structuredClone` (supported in Chrome/Android WebView). Warm boots could skip the compile step entirely, reducing bashInit from ~2630 ms to ~fetch-only (~200–400 ms for 15 MB total). Cost: invalidation logic (hash check vs. previously-stored hash). Tracked as a potential Phase 7 item.
2. **Lazy BashToolEnv init** — compile on first `bash` tool call rather than at boot. Reduces workerReady to ~250 ms but pushes the cost to the first agent bash use. Acceptable trade-off for conversational usage; bad for scripted workflows.
3. **Stronghold warm-up** — pre-derive the Argon2 KDF on a background thread during the splash screen. Difficult in a single-process WebView model.

## Notes

### scroll longtask baseline

The scroll benchmark uses a synthetic fixed DOM list (plain `div` elements with 8px padding), not the real `ChatView` message list. 0 longtasks for both 100 and 1000 items confirms the **browser's rendering engine** itself is not bottlenecked at this list size. Task 2 (message virtualization) will measure the real `ChatView` after it contains agent-generated messages with variable-height content.

### firstPaint at 168 ms

React's first render commit is very fast (< 200 ms). The app shows a "Booting agent…" spinner immediately; the full agent-ready UI appears after the worker boot. The sub-200 ms first paint means the user sees feedback quickly.

### Measurement limitations

- **"Send" tap → first streamed token** is not measured here. This requires driving the mock LLM through the full Pi RPC chat flow, which needs `sendPrompt` wired to a test seam. Deferred to Task 8 follow-up once the perf scaffold is in place.
- Scroll longtasks use a synthetic DOM list, not real `ChatView` output. See Task 2.
- All measurements are from the emulator (x86\_64 JIT, no throttling). Real Pixel hardware will differ; a real-device run should be added once Task 4's checklist is executed.

## TODO: WebKitGTK container boot baseline

**Tracked here per the `WORKER_BOOT_TIMEOUT` increase in `tests/webdriver/happy-path.spec.ts`.**

The spec timeout was raised from 30 s to 90 s on 2026-05-20 because the headless WebKitGTK container boot consistently exceeded 30 s. The dominant bottlenecks are believed to be:

1. **Stronghold Argon2 KDF** — 19 MiB memory, t=2, single-threaded. ~200 ms on Android emulator. Container CPU (no AES-NI or hardware acceleration) may be 5–20× slower.
2. **OPFS `createSyncAccessHandle()`** — not benchmarked on WebKitGTK. Each `primeSyncHandle` call may be slower than on Chromium.
3. **WASM compile** — exits immediately with `degraded=true` if WebKit lacks JSPI; not a bottleneck.

**Action required**: measure the actual container boot time using `dumpPerfTimings()` (added to `happy-path.spec.ts`) and update this doc. If the measured time is well under 90 s, tighten the timeout. If Argon2 is the dominant cost, evaluate whether the KDF parameters can be reduced for debug/test builds.
