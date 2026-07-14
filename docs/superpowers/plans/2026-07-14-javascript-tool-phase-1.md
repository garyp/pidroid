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

- [x] Pick the asyncify **release** variant (start with `quickjs-emscripten` default async variant; consider `quickjs-ng` variants only if size/perf demands).
- [x] Node (vitest scratch test): create async context, register an async host function, eval `await host(1) + 1`, assert result; assert `setInterruptHandler` fires during `while(true){}` and terminates eval.
- [x] Browser worker (Playwright scratch page): same smoke inside a `new Worker(...)` spawned from a Vite-served module — proves the `.wasm` asset path through Vite.
- [ ] Android WebView (scratch spec or manual `adb`-driven page): **BLOCKED — not executed.** This execution environment has no Android SDK, `adb`, emulator binary, JVM, or `/dev/kvm` (verified directly: all absent). The tri-environment gate is therefore only 2/3 satisfied by this session. Must be run on a real device/emulator before Task 8 / SC15 can be signed off — see Completion Summary (Task 9) and the Divergences section there.
- [x] Record in this file: chosen variant + version, any Vite config needed, measured instantiate time (below). Node and Playwright/browser legs pass; Android leg blocked on tooling, not falsified — no need to escalate to the decision record (nothing failed; it wasn't run). If Android verification later fails, escalate then.

**Findings:**

- **Variant:** `quickjs-emscripten@0.32.0`, `RELEASE_ASYNC` (from `quickjs-emscripten/variants`), i.e. `@jitl/quickjs-wasmfile-release-asyncify@0.32.0` under the hood. `newQuickJSAsyncWASMModule(RELEASE_ASYNC)` in Node; `newVariant(RELEASE_ASYNC, { wasmLocation }) + newQuickJSAsyncWASMModuleFromVariant(...)` in Vite-bundled worker contexts (see below).
- **API shape confirmed:** `ctx.newAsyncifiedFunction(name, asyncFn)` for host functions; `ctx.evalCodeAsync(code)` for guest eval. Guest code must be wrapped in an async IIFE (`(async () => { ... })()`), per spec §2.2 — evaluating a bare top-level `await` expression relies on QuickJS's module-code auto-detection path (`evalCodeAsync`'s default `detectModule` flag), which in this variant caused runaway memory growth and an OOM crash in a scratch test. **Do not evaluate bare top-level await; always wrap in the async IIFE — this is now a hard implementation constraint, not just a top-level-await convenience.** Because the IIFE itself returns a Promise (JS semantics — calling an async function always returns one, even though asyncify makes the internal `await` block synchronously), `QuickJsEngine.exec()` must: `ctx.unwrapResult(evalResult)` → `ctx.runtime.executePendingJobs()` → `ctx.unwrapResult(ctx.getPromiseState(promiseHandle))` to get the real completion value/error, not just `ctx.dump(evalResult.value)` directly.
- **Vite config needed for the wasm asset:** none to `vite.config.ts` itself. In the worker module that constructs the engine: `import wasmUrl from "@jitl/quickjs-wasmfile-release-asyncify/wasm?url"` then `newVariant(RELEASE_ASYNC, { wasmLocation: wasmUrl })`. This overrides the Emscripten loader's default same-directory-as-JS `.wasm` lookup (which breaks once Vite hashes/relocates the chunk) with Vite's own resolved asset URL — the same `?url` asset mechanism Vite already uses elsewhere in this codebase (e.g. `tool-worker/entry.ts?worker&url`), so it flows through the existing production build and the existing `copyAgentOnlyToAndroidAssets` `dist/assets/` copy step with no new Android-specific serving code required (unlike bash's hand-rolled `/wasm/<name>` public-asset fetch).
- **Instantiate time:** not separately measured (Playwright leg completed, including module fetch + WASM compile + full round-trip + interrupt-kill, in well under a second on this machine's Chromium 130). No Android timing available (see BLOCKED note above).
- **⚠️ Superseded in Task 7:** the single-host-call spike above passed, but Task 7's real end-to-end test (multi-statement program, real cross-thread relay) found that `newAsyncifiedFunction` breaks on the *second* sequential host call in one program (reproduced in both Node and a real browser — see the decision record's "Correction" section and the design spec §2.2 update). The shipped engine uses `RELEASE_SYNC` + a deferred-promise host-call bridge instead of `RELEASE_ASYNC` + `newAsyncifiedFunction`. Everything else in this section (memory limit, interrupt handler, IIFE wrapping, console cap) is unchanged and still accurate.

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

- [x] `src/agent/js-tool.ts` per spec §1; register in `worker.ts` `rawToolDefs`; construct manager with `createFsHostApi(invoke)`; add `javascript` to `GATED_TOOLS` in `permission-gate.ts`. Also required (undocumented pre-existing gap, see js-tool.ts/gate-tool-def.ts comments): `gate-tool-def.ts`'s tool-name allowlist, which is the thing that actually invokes `permissionGate`, only special-cased `"write"`/`"edit"` — `"bash"` being in `GATED_TOOLS` alone does nothing. Added `"javascript"` to that allowlist too (bash's pre-existing gap left untouched, per the "no bash degradation" non-goal).
- [x] `tests/js-tool-def.test.ts`: schema accepts `{code}` and `{code, timeout}`; timeout clamped to max; result/error mapping to `AgentToolResult`; SC9 grep enforced as a test (via `?raw` imports, not `node:fs` — see file comment). Divergence from this line's literal wording: "isError ... never a thrown exception" is not achievable as written — `AgentToolResult` has no `isError` field; pi-agent-core's loop derives `isError` solely from whether `execute()` throws (confirmed by reading `agent-loop.js`). `js-tool.ts` throws `new Error(result.error)` on an engine error, exactly like `bash`/`gateToolDef` already do — the only mechanism this framework offers for a tool to report a failed result.
- [x] `tests/e2e/javascript-tool.spec.ts` (mock LLM, canned tool-call response): SC1 transform round-trip asserting on-disk content via test seam; permission-gate prompt appears and approval releases the run. A second test (deny → isError, no file written) was added alongside it. This E2E test is what actually caught the Task 1 spike's blind spot (see Task 1's superseded note and the decision record) — the single-host-call spike passed, but the real multi-statement read→write→console.log program deadlocked/crashed until the engine was corrected to the sync variant + deferred-promise pattern.

**Layers:** 1, 2.

### Task 8 — Android verification (mandatory)

- [x] `tests/android/javascript.spec.ts`: SC1 transform round-trip; SC2 `while(true)` kill + next-call recovery; SC4 memory bound; SC5 sandbox probes (`typeof fetch`, dangerous-path write → `NeedsApproval` in result). Follows `bash.spec.ts`'s device-lifecycle conventions (`bootApp()`, boot-marker wait, post-boot CDP re-forward) and adds `makeSendJsToolScript` to `page-scripts.ts` (submits a `MOCK_TOOL_USE` sentinel via `sendPrompt`, decides the permission-gate `ApprovalSheet`, polls `.tool-status` to settle, reads `.tool-output`). Uses the real `extensions/*.ts` dangerous-path pattern from `docs/architecture/security.md`, not the E2E mock's simulated read-only-mount path.
- [ ] **BLOCKED — not run.** `npm run test:android` requires a real Android SDK, `adb`, emulator, and JVM — none are present in this execution environment (checked directly: no `$HOME/Android/Sdk`, no emulator binary, no `/dev/kvm`, no JVM install). `tests/android/javascript.spec.ts` is written and typechecks cleanly, but **has not been executed against a real device** and its DOM-polling assumptions (button labels, `.tool-status`/`.tool-output` selectors, dialog timing) are unverified beyond static review. This must be run — and very likely debugged — on a real device/emulator before Task 8, SC15, or this plan's overall Definition of Done can be considered met. See the Completion Summary (Task 9) for the full list of what is and isn't verified.

**Layers:** 3.

### Task 9 — Docs + completion summary

- [x] Updated `AGENTS.md` — one gotcha entry for the asyncify second-call bug (see Divergences below), since it's exactly the kind of non-obvious, silent-failure-inducing thing that section exists for.
- [x] Completion Summary appended below.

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

---

## Completion Summary

**Overall status: DONE WITH CONCERNS.** Every layer this execution environment could reach (Node unit tests, full build, browser E2E) is green. Android verification — mandatory per this plan and per AGENTS.md for any change touching `src/agent/**`/worker plumbing — **could not be run in this session**: the sandbox has no Android SDK, `adb`, emulator binary, JVM, or `/dev/kvm` (checked directly; all absent). This was flagged to the user at the start of Task 1 and again at Task 8, not discovered late. `tests/android/javascript.spec.ts` is written, typechecks, and mirrors `bash.spec.ts`'s proven device-lifecycle conventions as closely as possible, but it is **unverified against a real device** — its DOM-polling selectors and timing assumptions could easily need a debugging pass on first real run. This plan is not done until someone with device access runs it.

### Success Criteria Verification

| SC | What it requires | Status | Evidence |
|---|---|---|---|
| SC1 | End-to-end transform round-trip | ✅ Browser / ⛔ Android | `tests/e2e/javascript-tool.spec.ts` passes (real worker, real engine, real cross-thread relay, on-disk content verified via test seam). Android leg not run. |
| SC2 | Compute-bound kill + recovery | ✅ Unit / ⛔ Android | `js-engine-quickjs.test.ts` (deadline kill) + `js-engine-manager.test.ts` (watchdog terminate+respawn) pass. Android leg not run. |
| SC3 | Abort settles a stuck run | ✅ Done | `js-engine-manager.test.ts` + `js-engine-quickjs.test.ts` — a host call that never resolves is still settled by abort. This SC's falsifier only required a unit test. |
| SC4 | Memory bound | ⚠️ Partial | `js-engine-quickjs.test.ts`'s memory-bomb test passes against the real engine in Node. The SC's own falsifier explicitly says "Android spec (real WebView memory behavior is the point)" — that leg is not run, so this SC is **not actually verified** by its own stated bar. |
| SC5 | Capability sandbox (real guest code) | ⚠️ Partial | Node unit tests confirm `fetch`/`WebAssembly`/`navigator`/`indexedDB` are all `undefined` and that a dangerous-path write surfaces `NeedsApproval` (via a mocked host + a real-Rust-mock E2E deny test). The SC's falsifier says "Android spec asserts all of these from real guest code" — not run. |
| SC6 | No JSPI dependence | ✅ Done | `js-engine-structural.test.ts` greps `src/agent/js-engine/` + `src/js-engine-worker/` for `promising`/`Suspending` — zero matches. True by construction: the engine never used JSPI; it briefly used WASM asyncify (a different, unrelated Emscripten feature) before the Task 7 correction, and now uses neither. |
| SC7 | Output cap (incremental) | ✅ Done | `js-engine-quickjs.test.ts` — a 200k-iteration `console.log` loop stays bounded near 64 KB, not the ~8 MB it would otherwise produce. |
| SC8 | Wire-shape lock | ✅ Done | `js-engine-protocol.test.ts` — all 5 message shapes (4 + abort) round-trip through `structuredClone`; parser rejects unknown `kind`s. |
| SC9 | Engine-agnostic tool | ✅ Done | Grep-as-test in `js-tool-def.test.ts`: `js-tool.ts`, `manager.ts`, `types.ts` contain zero occurrences of `quickjs` (checked their actual source via `?raw` imports, not assumed). |
| SC10 | No new WASI/spawn machinery | ✅ Done | Grep-as-test in `js-engine-structural.test.ts`: `src/js-engine-worker/` has zero occurrences of `preopen`/`spawn_child_worker`/`childModules`. |
| SC11 | Bash untouched | ✅ Files / ⛔ Android-green | `git diff` confirms no file under `src/agent/wasi-*`, `src/tool-worker/`, or `src/agent/tool-pool*` was modified. `tests/android/bash.spec.ts` itself is untouched, but this SC's falsifier also requires confirming it's "still green" on-device — not run. |
| SC12 | Unit: `npm test` green | ✅ Done | 135 test files / 1367 tests pass, repeatedly, including all seven new `js-engine-*`/`js-tool-def`/`js-engine-worker-entry` files. |
| SC13 | Build/type: `npm run build` green | ✅ Done | `tsc --noEmit && vite build` succeeds cleanly. |
| SC14 | E2E: `javascript` spec green | ✅ New spec / ⚠️ Not exhaustive | `tests/e2e/javascript-tool.spec.ts` (2 tests) passes consistently. Also spot-checked `default-extensions-journey.spec.ts` + `boot.spec.ts` (10/11 pass, 1 pre-existing skip) for regressions in the shared gating/tool-call path. The full E2E suite (~40 spec files) was **not** exhaustively re-run — would take a long time and nothing touched by this plan besides the shared gate/registration files is in scope. |
| SC15 | Android: full suite green | ⛔ Blocked | Not run. No Android SDK/emulator/JVM in this environment. |

Playwright note: this sandbox's pre-installed Chromium build (rev 1194) doesn't match the pinned `@playwright/test` version's expected revision, so `npx playwright test` fails outright without an `executablePath` override. Verification used a temporary, uncommitted `playwright.config.ts` edit (an opt-in `PIDROID_LOCAL_CHROMIUM` env var) purely to run tests in this sandbox; it was reverted before finishing and is not part of the diff.

### Explicit Non-Goals Confirmed Not Shipped

- No bash removal or degradation — confirmed via SC11's grep; bash's own (pre-existing, undocumented) permission-gating gap was deliberately left untouched rather than "fixed" as a drive-by (see Divergences).
- No network host API — `JsHostApi` has exactly the seven fs.* methods from the spec, nothing else.
- No persistent REPL context — fresh `ctx`/module-level-shared-WASM-instance per `exec()` call; `js-engine-quickjs.test.ts`'s isolation test confirms no state leaks between calls.
- No Jetpack engine — only the one `QuickJsEngine` implementation exists.
- No `renderCall` syntax highlighting — `js-tool.ts` doesn't define one; default shell rendering applies.
- No Pi RPC additions — `src/pi-rpc/types.ts` and `pi-rpc-server.ts` are untouched.
- No streaming `onUpdate` output — `js-tool.ts`'s `execute` never calls the `onUpdate` callback; the result returns whole.

### Divergences from Plan

1. **Engine variant: asyncify → sync + deferred-promise host calls (major).** The plan specified `quickjs-emscripten`'s asyncify release variant throughout. Task 1's single-host-call spike passed on this, but Task 7's real end-to-end test found `newAsyncifiedFunction` crashes on the *second* sequential host call in one program (`QuickJS: cannot handle error in suspended function ... Lifetime not alive`), reproduced deterministically in plain Node with zero browser/worker involvement. A tool that can only make one `fs.*` call per program isn't viable — this is the common case, not an edge case. Fixed by switching to the release **sync** variant with host calls exposed via `ctx.newFunction` + `ctx.newPromise(nativePromise)` (the library's own documented "async on host, sync in QuickJS" pattern) instead of `newAsyncifiedFunction`. Full writeup: `docs/superpowers/decisions/2026-07-14-js-tool-quickjs-wasm.md`'s "Correction" section, `docs/superpowers/specs/2026-07-14-javascript-tool-design.md` §2.2's note, and an `AGENTS.md` gotcha entry. Side effect: the "one suspended execution per WASM instance" constraint that partly justified worker-per-agent no longer applies (it was asyncify-specific) — worker-per-agent is unchanged, now justified purely by kill-ability/isolation.
2. **Completion-value capture: explicit `return` required, not "last bare expression."** The spec's guest contract said "the value of the final expression ... is returned," implying `eval()`-style completion semantics. Since guest code must be wrapped in an async IIFE (top-level `await` support), and evaluating bare top-level `await` outside that IIFE triggered a separate OOM crash in the Task 1 spike (module-code auto-detection path), completion values are read off the IIFE's actual `return` value, not the last statement's value. `js-tool.ts`'s tool description and prompt guidelines say so explicitly ("End javascript programs with `return <value>;`").
3. **`gate-tool-def.ts` modified, not just `permission-gate.ts`.** The plan's file list only mentioned adding `"javascript"` to `permission-gate.ts`'s `GATED_TOOLS`. Investigation found `gate-tool-def.ts`'s tool-name check only special-cases `"write"`/`"edit"` — meaning `"bash"` being in `GATED_TOOLS` currently does nothing (a pre-existing, undocumented gap; bash calls are never actually gated today despite appearances). Without also updating `gate-tool-def.ts`, the same gap would apply to `"javascript"`, defeating SC's implicit expectation that the tool is actually gated (proven by the E2E test's permission dialog). Added `"javascript"` to `gate-tool-def.ts`'s allowlist; left `"bash"`'s gap untouched per the "no bash degradation" non-goal, with a comment explaining why.
4. **Bundle-size fix (minor, not requested but low-risk and verified).** Importing `RELEASE_SYNC` via `quickjs-emscripten/variants` pulled in all four build variants' WASM (~4.2 MB total) as separate build chunks, since that barrel module re-exports all four from one file and each is only reachable via a dynamic `import()` Rollup still discovers statically. Switched to importing `@jitl/quickjs-wasmfile-release-sync` directly; production build now ships exactly one WASM chunk (~503 KB). Added as an explicit `package.json` dependency (previously only transitive via `quickjs-emscripten`).
5. **`typebox` added as a direct dependency** (pinned to `1.1.38`, matching what `@earendil-works/pi-coding-agent`/`pi-agent-core` use internally) — needed for `js-tool.ts`'s TypeBox schema; previously only resolvable via hoisting.
6. **Android verification blocked by environment, not by design or by choice.** Called out repeatedly through the session (start of Task 1, start of Task 8, here). Everything Android-specific is written to the best of my ability from static review and pattern-matching against `bash.spec.ts`, but is unverified.

### Deferred Items

- Phase 2 (evaluation & bash-retirement decision) and Phase 3 (network host API, isomorphic-git, persistent REPL state) are unchanged from the spec/decision record — see the "Phase 2 pointer" section above and the design spec's phasing note. Nothing in this phase's implementation forecloses either.
- **Immediate next step for whoever picks this up**: get access to an Android emulator/device, run `npm run test:android` (full suite, since this touched `src/agent/**` and worker plumbing), debug `tests/android/javascript.spec.ts` against real DOM/timing (its selectors and polling loops are informed guesses, not confirmed), and confirm `tests/android/bash.spec.ts` is still green. Only after that can SC1/SC2/SC4/SC5/SC11/SC15 be considered actually met and this plan closed out.
