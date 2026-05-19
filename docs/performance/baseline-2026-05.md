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

## Results

| Metric | Measured | Target | Status |
|---|---|---|---|
| Cold launch → reactRenderStart | 160 ms | — | baseline |
| Cold launch → firstPaint | 168 ms | < 1500 ms | PASS |
| Cold launch → workerReady | 4078 ms | < 3000 ms | MISS |
| bash `echo hello` end-to-end | 55 ms | < 300 ms | PASS |
| bash `echo hello` exit code | 0 | 0 | PASS |
| 100-msg scroll longtasks | 0 | 0 | PASS |
| 1000-msg scroll longtasks | 0 | 0 | PASS |

## Notes

### workerReady at 4078 ms (target < 3000 ms)

The 4-second worker boot is dominated by the agent worker's async initialization chain in `src/agent/worker.ts`: OPFS init, SessionManager.create (file I/O for the session directory), ModelRegistry.create (reads models.json from OPFS), BashToolEnv.initialize (loads wash.wasm and coreutils.wasm via `asset_serving`), plus the full JSPI warm-up on the first tool invocation. This is the primary target for Task 8 (performance polish).

Key contributors to investigate (in order of likely impact):
1. **WASM load latency** — wash.wasm + coreutils.wasm are fetched via Tauri `asset_serving` on every cold boot; caching them in OPFS after first load could shave ~500–1000 ms
2. **SessionManager cold OPFS I/O** — creating the sessions directory tree on a fresh install involves several sync-handle prime + write operations
3. **ModelRegistry** — reads and parses models.json on every boot; could be cached in memory across restarts if the worker survives backgrounding (Task 5)

### scroll longtask baseline

The scroll benchmark uses a synthetic fixed DOM list (plain `div` elements with 8px padding), not the real `ChatView` message list. 0 longtasks for both 100 and 1000 items confirms the **browser's rendering engine** itself is not bottlenecked at this list size. Task 2 (message virtualization) will measure the real `ChatView` after it contains agent-generated messages with variable-height content.

### firstPaint at 168 ms

React's first render commit is very fast (< 200 ms). The app shows a "Booting agent…" spinner immediately; the full agent-ready UI appears after the 4 s worker boot. The sub-200 ms first paint means the user sees feedback quickly — the 4 s workerReady gap is where the perceived slowness lives.

### Measurement limitations

- **"Send" tap → first streamed token** is not measured here. This requires driving the mock LLM through the full Pi RPC chat flow, which needs `sendPrompt` wired to a test seam. Deferred to Task 8 follow-up once the perf scaffold is in place.
- Scroll longtasks use a synthetic DOM list, not real `ChatView` output. See Task 2.
- All measurements are from the emulator (x86\_64 JIT, no throttling). Real Pixel hardware will differ; a real-device run should be added once Task 4's checklist is executed.
