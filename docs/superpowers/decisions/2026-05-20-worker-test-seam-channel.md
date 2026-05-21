# Decision: Worker test-seam channel — parallel sub-protocol, not Pi RPC commands

**Status:** Accepted (2026-05-20)
**Commits:** `0e3f81f` (initial worker-routed OPFS writes), `447a8fe` (discriminated-union types)
**Related files:** `src/agent/worker-test-types.ts`, `src/agent/worker.ts`, `src/pi-rpc/client.ts`, `src/test-seam.ts`

## Context

Android emulator specs need to write OPFS files (extensions, sessions, resources) from the test harness before the agent worker reads them. On Android, the main WebView (`http://tauri.localhost/`) and the service WebView (`https://appassets.androidplatform.net/`) are **different OPFS origins**. Test code running in the main WebView's CDP session cannot write to the service WebView's OPFS — the agent worker would never see those files.

The fix requires routing OPFS test writes *through* the worker itself. The question was how to express that channel.

## Why not Pi RPC commands

Pi RPC commands (`src/pi-rpc/types.ts`) are the production protocol between the UI and the agent worker. Adding test-only commands to it has several problems:

1. **Protocol pollution.** Test-only commands appear in the command union type and must be handled in `pi-rpc-server.ts`, adding dead production code paths.
2. **Type leakage.** `src/pi-rpc/types.ts` is kept structural and import-free by convention so the wire protocol evolves independently. Importing test seam types there breaks the convention.
3. **Build size.** Test-only handlers compiled into production bundles increase APK size.
4. **Precedent.** Once one test-only command is in Pi RPC, the bar for the next one lowers.

The Stronghold workaround that was replaced by `4cba478` (see `2026-05-20-stronghold-vendored-patch.md`) had previously added `test_set_credential` and `test_remove_credential` Pi RPC commands — their removal in `4cba478` was a cleanup win precisely because they had leaked into the production protocol.

## Decision: marker-tagged sub-protocol

Messages with `__pidroidWorkerTest: true` are routed *around* the Pi RPC dispatcher on both sides:
- **Worker side (`worker.ts`):** the `onmessage` handler checks for `__pidroidWorkerTest` before passing to the Pi RPC server. The handler is compiled in only when `PIDROID_TEST_SEAM=1` (Vite define stripping).
- **Client side (`client.ts`):** `_sendWorkerTestMessage()` attaches `__pidroidWorkerTest: true` and a sequence number; the reply listener checks the same marker.

Types are defined in `src/agent/worker-test-types.ts`:
- `WorkerTestOp` — the op-only payload (public API for call sites in `test-seam.ts`)
- `WorkerTestRequest` / `WorkerTestResponse` — full wire envelopes with the marker and seq
- `assertNever()` — exhaustiveness check in the worker's switch

The wire format is intentionally stable: adding a new op just adds a case to `WorkerTestOp` (TypeScript's `assertNever` will flag missing handler at compile time).

## Pattern for future test-seam operations

If a new test helper needs the worker's execution context (e.g., clearing WASM module cache, resetting session state), add a new op to `WorkerTestOp` and handle it in the worker's test-seam switch. Do NOT add a Pi RPC command.

If a test helper only needs the main-thread context (e.g., clearing Stronghold), it belongs in `test-seam.ts` directly as a `window.__pidroidTest` helper without routing through the worker.

## Consequences

**Positive:**
- Pi RPC protocol stays clean — zero test-only commands.
- Test-seam code is stripped from production builds by the `PIDROID_TEST_SEAM=1` guard.
- TypeScript exhaustiveness check (`assertNever`) prevents unhandled op cases silently at compile time.

**Negative:**
- Two message-passing protocols in the worker (Pi RPC + test-seam sub-protocol). Future maintainers need to know both exist.
- The `__pidroidWorkerTest` marker is a convention, not a structural separation — a future refactor that removes the marker check would silently send test messages to the Pi RPC dispatcher.
