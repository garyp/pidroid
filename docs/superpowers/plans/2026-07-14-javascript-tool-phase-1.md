# JavaScript Tool — Phase 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship a `javascript` tool end-to-end: the LLM submits a program; it runs in a fresh QuickJS context inside a **dedicated engine worker**, against a capability-scoped `fs` host API backed by the existing Tauri `fs_bridge`; console output + completion value come back as the tool result; runaway code is killed by a VM deadline interrupt with a `worker.terminate()` watchdog behind it. Bash is untouched — this phase adds the tool alongside it for evaluation.

**Spec:** [`../specs/2026-07-14-javascript-tool-design.md`](../specs/2026-07-14-javascript-tool-design.md) (architecture, contracts, security model). **Decision record:** [`../decisions/2026-07-14-js-tool-quickjs-wasm.md`](../decisions/2026-07-14-js-tool-quickjs-wasm.md) (why QuickJS-in-WASM, why a dedicated worker, why worker-per-agent). Do not relitigate those choices inside this plan; if Task 1's spike falsifies an assumption, stop and update the decision record first.

**Tech stack:** TypeScript strict (`verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters`), `quickjs-emscripten` (asyncify release variant — pinned in Task 1), Vite, Tauri 2.x, vitest (Node env), Playwright, Android emulator suite.

**Limits (constants, one module):** default timeout 60 000 ms; max timeout 300 000 ms; watchdog grace 5 000 ms; abort terminate-fallback 2 000 ms; engine memory limit 64 MB; output cap 64 KB; global worker cap 2; idle teardown 5 min.

---

## Success Criteria (Definition of Done)

Phase 1 is complete when **every** box below is checkable. Each is falsifiable.

**Functional**
- [ ] **SC1 — End-to-end transform.** With the mock LLM driving a `javascript` tool call, guest code reads a seeded file via `fs.readFile`, transforms it, writes via `fs.writeFile`, and `console.log`s a summary; the tool result contains the summary and the written file has the transformed content. **Falsify:** Playwright e2e + Android spec assert the file content on disk (via test seam), not just the tool-result text.
- [ ] **SC2 — Compute-bound kill + recovery.** `while(true){}` with `timeout: 2000` returns a timeout error at the deadline (interrupt) or watchdog (terminate); the **next** tool call on the same agent succeeds (proves respawn). **Falsify:** unit test on `JsEngineManager` with a stubbed wedge asserts terminate + map-entry drop + successful respawn; Android spec runs the real loop.
- [ ] **SC3 — Abort.** Aborting mid-run (signal) rejects the run with an abort error; a compute-bound guest is terminated within the 2 s fallback. **Falsify:** unit test with a host call that never resolves; abort must still settle the run.
- [ ] **SC4 — Memory bound.** A guest that grows an array unboundedly fails with a memory-limit error; the app and agent worker stay alive; next call succeeds. **Falsify:** Android spec (real WebView memory behavior is the point).
- [ ] **SC5 — Capability sandbox.** Inside the guest: `typeof fetch === "undefined"`, `typeof WebAssembly === "undefined"` (host's, not guest's), no `navigator`, no OPFS. A `fs.writeFile` to a dangerous path (extensions dir) surfaces the Rust `NeedsApproval:` error in the tool result. **Falsify:** Android spec asserts all of these from real guest code.
- [ ] **SC6 — No JSPI dependence.** The JS tool works with `WebAssembly.promising` absent. **Falsify:** `grep -rn "promising\|Suspending" src/agent/js-engine/ src/js-engine-worker/` returns zero matches; unit tests run under Node without JSPI flags.
- [ ] **SC7 — Output cap.** A `console.log` loop producing >64 KB returns truncated output with the truncation marker and does not OOM the worker. **Falsify:** unit test asserts the buffer stops growing at the cap (incremental enforcement, not post-hoc slice).
- [ ] **SC8 — Wire-shape lock.** The four engine-worker protocol messages (`js_run`/`js_result`/`js_host_call`/`js_host_result`) have shape tests, per the wire-shape bug pattern in `docs/dev/test-infrastructure.md`.

**Structural**
- [ ] **SC9 — Engine-agnostic tool.** The `ToolDefinition` and manager import only `JsEngine`/`JsHostApi` types. **Falsify:** `grep -rn "quickjs" src/agent/js-tool.ts src/agent/js-engine/manager.ts src/agent/js-engine/types.ts` returns zero matches.
- [ ] **SC10 — No new WASI/spawn machinery.** The engine worker has no preopens, no child-spawn relay, no module transfer. **Falsify:** `grep -rn "preopen\|spawn_child_worker\|childModules" src/js-engine-worker/` returns zero matches.
- [ ] **SC11 — Bash untouched.** No file under `src/agent/wasi-*`, `src/tool-worker/`, or `src/agent/tool-pool*` is modified; `tests/android/bash.spec.ts` still green.

**Quality gates (all four test layers, per repo policy)**
- [ ] **SC12 — Unit:** `npm test` green (engine, manager, host-api, protocol, tool-def suites added).
- [ ] **SC13 — Build/type:** `npm run build` green.
- [ ] **SC14 — E2E:** `npm run test:e2e -- javascript` green (mock-LLM tool round-trip + permission-gate prompt).
- [ ] **SC15 — Android:** `npm run test:android` green including new `tests/android/javascript.spec.ts` (mandatory — this feature is exactly the WASM/MessagePort/CSP shape that has diverged between unit and Android before). `npm run test:android:bash` also green (SC11).

**Explicit non-goals (asserting these did NOT ship is part of done)**
- No bash removal or degradation; no network host API; no persistent REPL context; no Jetpack engine; no `renderCall` syntax highlighting; no Pi RPC additions; no streaming `onUpdate` output.

---

## File Structure

**New files:**
- `src/agent/js-engine/types.ts` — `JsEngine`, `JsExecResult`, `JsHostApi`, the four wire message types, and the limits constants. Platform-agnostic; imported by agent worker, engine worker, and tests.
- `src/agent/js-engine/quickjs-engine.ts` — `QuickJsEngine implements JsEngine`: context lifecycle, async host-function registration, console capture with incremental 64 KB cap, deadline+abort interrupt handler, memory limit, result serialization (`JSON.stringify` → `String` fallback), error formatting (message + guest stack).
- `src/agent/js-engine/host-api.ts` — `createFsHostApi(invoke): JsHostApi` backed by `fs_read_file`/`fs_write_file`/`fs_stat`/`fs_readdir`/`fs_exists`/`fs_mkdir` + a JS glob walk (reuse the `findOps` walk pattern from `execution-env-adapter.ts`, including its ENOENT tolerance).
- `src/agent/js-engine/manager.ts` — `JsEngineManager`: agentKey→worker map, lazy spawn via injected spawn function, global semaphore (cap 2), per-run watchdog (`timeout + 5 s` → terminate + respawn), abort (message + 2 s terminate fallback), idle teardown (5 min), host-call relay handler (fulfills `js_host_call` via a `JsHostApi`).
- `src/js-engine-worker/entry.ts` — engine worker: static import of the QuickJS variant, `js_run` handler constructing `QuickJsEngine` with host stubs that relay `js_host_call` over the port.
- `src/agent/js-tool.ts` — `createJavascriptToolDefinition(cwd, { manager })`: TypeBox `{ code, timeout? }` schema, description/promptSnippet/promptGuidelines per spec §1, `executionMode: "sequential"`, execute → `manager.run`.
- Tests: `tests/js-engine-quickjs.test.ts`, `tests/js-engine-manager.test.ts`, `tests/js-engine-host-api.test.ts`, `tests/js-engine-protocol.test.ts`, `tests/js-tool-def.test.ts`, `tests/e2e/javascript-tool.spec.ts`, `tests/android/javascript.spec.ts`.

**Modified files:**
- `package.json` — add `quickjs-emscripten` + the pinned variant package.
- `vite.config.ts` — whatever the Task 1 spike shows is needed to serve the variant's `.wasm` in the worker bundle (expected: an `optimizeDeps`/asset include; keep it minimal and comment why).
- `src/lib/worker-tauri-host.ts` — new `spawn_js_engine_worker` message kind (same shape as `spawn_tool_worker`, minus child-spawn relaying and module transfer).
- `src/agent/worker-tauri-proxy.ts` — `spawnJsEngineWorker()` counterpart.
- `src/agent/worker.ts` — construct `JsEngineManager` (with `createFsHostApi(invoke)`), add `createJavascriptToolDefinition(...)` to `rawToolDefs`.
- `src/extensions-default/permission-gate.ts` — add `javascript` to `GATED_TOOLS`.
- `AGENTS.md` — one gotcha entry if Task 1 surfaces a non-obvious serving/CSP constraint; otherwise no edit.

**Unchanged (relied on as-is):** all `wasi-*`/`tool-pool*`/`tool-worker` files (SC11); `ExecutionEnvAdapter`; Rust `fs_bridge` and mount registry; Pi RPC contract; CSP (`wasm-unsafe-eval` already present).

---

## Tasks

### Task 1 — Tri-environment spike: pin the QuickJS variant (BLOCKING GATE)

The one assumption this plan cannot survive being wrong about: the asyncify variant instantiates and round-trips an async host function in all three environments. Do this before writing any production code.

- [ ] Pick the asyncify **release** variant (start with `quickjs-emscripten` default async variant; consider `quickjs-ng` variants only if size/perf demands).
- [ ] Node (vitest scratch test): create async context, register an async host function, eval `await host(1) + 1`, assert result; assert `setInterruptHandler` fires during `while(true){}` and terminates eval.
- [ ] Browser worker (Playwright scratch page): same smoke inside a `new Worker(...)` spawned from a Vite-served module — proves the `.wasm` asset path through Vite.
- [ ] Android WebView (scratch spec or manual `adb`-driven page): same smoke inside a worker in the real app shell — proves the Tauri asset-protocol serving + CSP `wasm-unsafe-eval` path. Record load+instantiate time.
- [ ] Record in this file: chosen variant + version, any Vite config needed, measured instantiate time. If any environment fails and no variant fixes it, STOP — escalate to the decision record before proceeding.

**Layers:** spike only (throwaway tests deleted or promoted in later tasks).

### Task 2 — Types, protocol, constants

- [ ] `src/agent/js-engine/types.ts` per File Structure. Wire messages: `{kind:"js_run", id, code, timeout}`, `{kind:"js_result", id, output, error?}`, `{kind:"js_host_call", id, method, args}`, `{kind:"js_host_result", id, value?, error?}` — plus `{kind:"js_abort", id}`.
- [ ] `tests/js-engine-protocol.test.ts`: shape tests for all five messages (SC8) — assert a round-trip through `structuredClone` and reject unknown `kind`s in the parser helper.

**Layers:** 1.

### Task 3 — `QuickJsEngine`

- [ ] Implement per spec §2.2: fresh runtime/context per exec, 64 MB memory limit, interrupt handler checking `deadline` + abort flag, asyncified host functions that re-throw host errors into the guest, console capture with **incremental** 64 KB cap (SC7), async-IIFE wrapping (top-level await), result serialization + error formatting per spec §1.
- [ ] `tests/js-engine-quickjs.test.ts` (runs the real engine in Node — same bytes as production): happy path with completion value; console ordering; host fn round-trip; host error → guest `try/catch` sees message; uncaught guest throw → `error` with stack; `while(true)` + 500 ms deadline → timeout error; memory bomb → memory error; output cap; non-serializable completion value falls back to `String`.

**Layers:** 1. (The engine is deliberately testable at layer 1 with production bytes — that is a main reason WASM won the substrate decision.)

### Task 4 — fs host API

- [ ] `src/agent/js-engine/host-api.ts` per File Structure. Path handling identical to `ExecutionEnvAdapter` (absolute POSIX paths through to `fs_bridge`; resolve cwd-relative against `VIRTUAL_CWD`).
- [ ] `tests/js-engine-host-api.test.ts` with a mocked `invoke`: each method maps to the right command + args; glob walk honors `ignore`-free v1 semantics, ENOENT tolerance, and result limit; `NeedsApproval:` error from `invoke` propagates with message intact.

**Layers:** 1.

### Task 5 — Engine worker + spawn plumbing

- [ ] `src/js-engine-worker/entry.ts` per File Structure: one in-flight run, `js_abort` sets the engine's abort flag, host stubs relay over the port with id correlation.
- [ ] `spawn_js_engine_worker` in `src/lib/worker-tauri-host.ts` + `spawnJsEngineWorker()` in `worker-tauri-proxy.ts`. Mirror the existing late-crash detection (`{type:"crashed"}` through the port) — this is a known bug shape (see phases-overview Phase 3c-followup notes).
- [ ] Unit-test the entry's message handling with a fake port (`tests/js-engine-manager.test.ts` may host these or a dedicated file if it grows).

**Layers:** 1 (+ the real spawn path is exercised at layers 2–3 in Tasks 7–8).

### Task 6 — `JsEngineManager`

- [ ] Implement per spec §2.4. Spawn function injected (testability); semaphore cap 2; watchdog terminate + map-drop + lazy respawn; abort message + 2 s terminate fallback; idle teardown timer; defensive per-worker serialization; host-call fulfillment via injected `JsHostApi`.
- [ ] `tests/js-engine-manager.test.ts` with fake workers: lazy spawn once per agentKey; second agentKey → second worker; cap 2 queues the third FIFO; watchdog fires on silent worker → terminate + next run respawns (SC2); abort settles a run whose host call never resolves (SC3); worker crash message rejects the in-flight run; idle teardown terminates and a later run respawns (worker-restart bug shape).

**Layers:** 1.

### Task 7 — ToolDefinition, registration, gating, E2E

- [ ] `src/agent/js-tool.ts` per spec §1; register in `worker.ts` `rawToolDefs`; construct manager with `createFsHostApi(invoke)`; add `javascript` to `GATED_TOOLS` in `permission-gate.ts`.
- [ ] `tests/js-tool-def.test.ts`: schema accepts `{code}` and `{code, timeout}`; timeout clamped to max; result/error mapping to `AgentToolResult` (`isError` on error, never a thrown exception); SC9 grep enforced as a test (read the two files, assert no `quickjs` substring).
- [ ] `tests/e2e/javascript-tool.spec.ts` (mock LLM, canned tool-call response): SC1 transform round-trip asserting on-disk content via test seam; permission-gate prompt appears and approval releases the run.

**Layers:** 1, 2.

### Task 8 — Android verification (mandatory)

- [ ] `tests/android/javascript.spec.ts`: SC1 transform round-trip; SC2 `while(true)` kill + next-call recovery; SC4 memory bound; SC5 sandbox probes (`typeof fetch`, dangerous-path write → `NeedsApproval` in result). Follow the `bash.spec.ts` device-lifecycle conventions (`fileParallelism` is already off).
- [ ] Run `npm run test:android` (full suite — this touched `src/agent/**` and worker plumbing, so per AGENTS.md the bash subset alone is not sufficient) and confirm `bash.spec.ts` unaffected (SC11).

**Layers:** 3.

### Task 9 — Docs + completion summary

- [ ] Update `AGENTS.md` only if Task 1 produced a non-obvious gotcha (serving path, CSP interaction, variant pinning). Do not add noise otherwise.
- [ ] Append a **Completion Summary** to this file: Success Criteria Verification table, Explicit Non-Goals Confirmed Not Shipped, Divergences from Plan, Deferred Items (Phase 2 evaluation protocol pointer).

**Layers:** —.

---

## Task dependency order

Task 1 gates everything. Then 2 → {3, 4, 5} in parallel → 6 → 7 → 8 → 9. Tasks 3/4/5 share only `types.ts`.

## Risks & mitigations

| Risk | Mitigation |
|---|---|
| QuickJS variant fails on Android WebView (serving/CSP/instantiate) | Task 1 is a blocking tri-environment gate before any production code |
| Asyncify state wedges (known asyncify failure mode) | Watchdog terminate + respawn is designed-in (SC2), not an afterthought |
| Guest-visible behavior differs Node vs Android | Same engine bytes on all layers; Android spec re-runs the sandbox/kill probes (SC15) |
| Output/memory blowups on-device | Incremental output cap (SC7), engine memory limit (SC4), semaphore cap 2 |
| Silent divergence between wire shapes | SC8 shape tests; parser rejects unknown kinds |

## Phase 2 pointer (not this plan)

Evaluation protocol for the bash-retirement decision: a fixed task set run twice (bash-only vs javascript-only tool profiles) on the emulator, judged on completion rate, tool-call count, and failure modes. Outcome updates the decision record and, if the JS tool wins, a dedicated deletion plan for the WASI subsystem (~4,700 LOC inventory is in the decision record).
