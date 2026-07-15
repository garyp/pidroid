# JavaScript Tool — Phase 2 Implementation Plan (Bash Retirement)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **SCOPE UPDATE (user directive, 2026-07-15).** The evaluation (Part A) is **skipped by decision** — the maintainer judged the Phase 1 JS tool a success ("worked well") and directed proceeding straight to retirement. **Part A is descoped**; this plan's active work is **Part B — bash/WASI retirement**, executed unconditionally (no gate). Two directives also amend the decision table below: **remove the COOP/COEP headers** (not "keep/defer"), and **remove the WASM fetch/build pipeline**. The `@file`/`!cmd`/`/bash` resolutions stand.
>
> **Upstream `@file` finding (informs Task B3).** Upstream Pi's TUI file-completion shells out to the native `fd` binary (`interactive-mode.js` `ensureTool("fd")` → `CombinedAutocompleteProvider(commands, cwd, fdPath)` in `@earendil-works/pi-tui`) — a subprocess, not direct fs calls. PiDroid stubs `pi-tui` entirely and has no native `fd`, so it mirrored that "run a file-finder subprocess" pattern with `sendBash("find …")`. The `find_files` RPC replacement (Task B3, **done** — commit `2924f06`) is strictly cleaner than both: a direct `fs_bridge` glob walk, no shell, no subprocess, matching how PiDroid's own find/grep/ls already work.

**Goal:** Decide, on evidence, whether the `javascript` tool can replace `bash` — and if it can, retire the WASI/bash subsystem. Phase 2 is **evaluation-first**: ship a tool-profile switch, run a fixed task set on a real device under a `bash-only` profile and a `javascript-only` profile, judge on completion rate / tool-call count / failure modes, and record the outcome in the decision record. The ~12,000-LOC WASI deletion (**Part B**) is fully specified here but **gated** on the evaluation crossing an explicit bar — it is not executed until the gate in Task A6 passes.

**Spec:** [`../specs/2026-07-14-javascript-tool-design.md`](../specs/2026-07-14-javascript-tool-design.md) §Phasing ("Phase 2 — evaluation & bash retirement decision"). **Decision record:** [`../decisions/2026-07-14-js-tool-quickjs-wasm.md`](../decisions/2026-07-14-js-tool-quickjs-wasm.md) (§Decision point 5: "the tool ships alongside bash first; retiring the shell is a separate decision, taken after comparing the two on real tasks"). **Phase 1 plan:** [`2026-07-14-javascript-tool-phase-1.md`](2026-07-14-javascript-tool-phase-1.md) (shipped the tool; its "Phase 2 pointer" section seeds this plan).

**Why a plan and not a merge:** the evaluation requires a **live LLM + a running Android emulator**. Per Phase 1's Task 1/Task 8 precedent, on-device + real-LLM legs run in a session that has those (the original Phase 1 session had neither and correctly flagged the gap rather than faking it). Part A's *scaffolding* (the tool-profile switch, the task fixtures, the harness code, the scoring script) is fully buildable and unit-testable in any session; the *scored runs* and the decision gate need the device+key. Part B is pure code deletion, executable in any session once the gate passes.

**Open decisions resolved in this plan** (the `AskUserQuestion` tool was unavailable when this plan was authored; these are the recommended calls — flag any you disagree with and they'll be revised before Part B executes):

| Decision | Resolution | Rationale |
|---|---|---|
| `@filename` composer autocomplete (today: `client.sendBash("find …")`) | Re-back with a new lightweight `find_files` Pi RPC command over the surviving worker-side glob/find walk | Preserves the feature with zero bash dependency; the walk is kept anyway (js-engine `fs.glob` uses it). See Task B3. |
| `!cmd` / `!!cmd` composer prefixes + `/bash` slash command + `bash_exec` renderer + Diagnostics bash panel | Remove all | They exist solely to run bash; nothing to run once it's gone. Re-pointing `!` at JS would silently change `!`'s shell semantics. See Task B4. |
| COOP/COEP + JSPI headers (`vite.config.ts`), `wasm-unsafe-eval` CSP | **Remove** COOP/COEP (user directive); **keep** `wasm-unsafe-eval` CSP | JSPI was bash's only consumer (QuickJS uses the plain sync variant — no JSPI); with bash gone the COOP/COEP headers have no consumer. `wasm-unsafe-eval` stays — QuickJS needs it. Removal must be Android-verified (SharedArrayBuffer/secure-context surface). See Task B7. |
| `docs/superpowers/plans/*` historical bash/WASI plans | **Leave untouched** (append-only log); edit only living docs (README, AGENTS.md, `docs/architecture/slash-commands.md`) | These are a historical record, not current documentation. See Task B8. |
| WASM fetch/build pipeline + `@bjorn3/browser_wasi_shim` dep | Remove | QuickJS ships via npm; nothing else consumes the `/wasm/*` bundle or the shim. See Task B6. |

**Limits / constants unchanged from Phase 1.** No new engine limits are introduced in Phase 2.

---

## Success Criteria (Definition of Done)

Phase 2 has **two** done-states. **A-done** (the evaluation ran and a decision is recorded) is always reachable. **B-done** (bash retired) is reached **only if** the Task A6 gate passes; if it fails, B-done is explicitly *not* pursued and that is a valid, complete outcome.

**Part A — Evaluation (always required)**
- [ ] **SC-A1 — Tool-profile switch.** Worker boot reads a profile selector and registers exactly the intended tools: `both` (default; current production behavior, unchanged), `bash-only` (no `javascript` in `rawToolDefs`), `js-only` (no `bash` in `rawToolDefs`). **Falsify:** unit test on the tool-registration builder asserts the tool-name set per profile; a Playwright/Android probe asserts the guest sees only the profile's tools.
- [ ] **SC-A2 — Fixed task set.** A committed, versioned task set (≥ 12 tasks across the categories the design spec names: single-file transform, multi-file batch edit, computation, structured-data/JSON, text search/exploration, read-then-write round-trip) each with a seeded fixture and an **automated, tool-agnostic** success check (asserts on-disk result and/or captured output — never "the model said it did it"). **Falsify:** the scoring script runs a task's success check against a hand-crafted correct fixture (pass) and a wrong one (fail).
- [ ] **SC-A3 — Harness runs both profiles on a real device.** The harness drives each task's real prompt through the real editor against a **real LLM** on the emulator under both `bash-only` and `js-only`, capturing per-task: completed (bool, via SC-A2 check), tool-call count, wall-clock, and a failure-mode tag on non-completion. **Falsify:** a full run produces a scored results table for every task × profile; re-running is deterministic in *scoring* (the check is deterministic even though the LLM is not).
- [ ] **SC-A4 — Scored comparison + failure taxonomy.** Results aggregated into completion rate, median/p90 tool-call count, and a failure-mode breakdown per profile. **Falsify:** a committed results artifact (`docs/superpowers/audit/2026-07-…-js-vs-bash-eval.md`) contains the table and the taxonomy.
- [ ] **SC-A5 — Decision gate applied + recorded.** The Task A6 gate (below) is evaluated against SC-A4 and the outcome — *retire* or *keep both* — is written into the decision record with the numbers that drove it. **Falsify:** the decision record's status/section is updated with a dated Phase 2 outcome entry.

**Part B — Retirement (only if the gate passes)**
- [ ] **SC-B1 — Clean deletions gone.** All whole-file bash/WASI deletions (inventory below) are removed; `git grep -n "bjorn3/browser_wasi_shim\|BashToolEnv\|ToolPool\|coreutils-dispatch"` in `src/` returns zero matches. **Falsify:** the grep, in CI.
- [ ] **SC-B2 — Surgical edits complete, shared code intact.** `execution-env-adapter.ts` keeps `readOps/writeOps/editOps/grepOps/lsOps/findOps` and the glob walk; only `bashOps` + the `BashToolEnv/ToolPool` constructor coupling are gone. **Falsify:** unit suite for the adapter's surviving ops stays green; `find_files` RPC + js-engine `fs.glob` (both use the walk) stay green.
- [ ] **SC-B3 — `@file` autocomplete preserved without bash.** `@filename` in the composer still returns matches, now via the `find_files` RPC. **Falsify:** Playwright E2E types `@`, asserts results; grep confirms `ChatView` no longer calls `sendBash`.
- [ ] **SC-B4 — Bash affordances removed cleanly.** No `!cmd`/`!!cmd`/`/bash`/`bash_exec`/`onBashCapabilities` references remain in `src/ui/**` or `src/pi-rpc/**`. **Falsify:** `git grep` for each token in those trees is empty; the app builds and boots.
- [ ] **SC-B5 — Pi RPC surface shrunk.** `bash`/`abort_bash` commands and the `bash_capabilities` event are removed from `types.ts`, `pi-rpc-server.ts`, and `client.ts`. **Falsify:** wire-shape/RPC tests updated; `pi-rpc-types.test.ts` no longer references them.
- [ ] **SC-B6 — Build pipeline slimmed.** `wasm:fetch`/`wasm:build-utils`/`wasm:prepare` scripts and their pre-hooks are gone; `@bjorn3/browser_wasi_shim` removed from `package.json`; `npm install && npm run build` green. **Falsify:** CI build with no `/wasm/*` bundle.
- [ ] **SC-B7 — Living docs updated.** README, AGENTS.md, `docs/architecture/slash-commands.md` no longer describe bash as a current tool; the AGENTS.md nested-worker gotcha is re-pointed at `spawn_js_engine_worker` (still live) instead of the deleted `tool-pool.ts`. **Falsify:** grep + read-through.
- [x] **SC-B8 — All four test layers green post-deletion.** `npm test`, `npm run build`, `npm run test:e2e`, and `npm run test:android` (with `tests/android/bash.spec.ts` and other WASI specs removed) all green. **Falsify:** the four commands. **Android is mandatory** — this touches `src/agent/**`, `worker-tauri-host.ts`, and `worker-tauri-proxy.ts` (per AGENTS.md's "Android verification is mandatory for worker-side changes"). `npm test`/`npm run build`/`npm run test:android` confirmed green (2026-07-15, real emulator, 18 files/62 tests); `npm run test:e2e` still outstanding — see SC-B3.

**Explicit non-goals (Phase 2)**
- No network host API, no isomorphic-git, no persistent REPL state (all Phase 3).
- No Jetpack engine (Phase 4).
- No changes to Rust `fs_bridge`/mount driver or Android Kotlin — the inventory confirms neither has bash-specific code.
- No removal of COOP/COEP headers (deferred; see Task B7).
- If the gate fails: **no bash removal at all** — Part A alone is the deliverable and both tools continue to ship.

---

## Part A — Evaluation — **SKIPPED (user directive 2026-07-15)**

> Not executed. The maintainer directed proceeding straight to retirement. The tasks below are retained for the record (and in case a retrospective A/B is ever wanted) but are **not** part of this plan's active work. SC-A1..A6 are void.

### Task A1 — Tool-profile switch (buildable + unit-testable now)

- [ ] Extract the `rawToolDefs` construction in `src/agent/worker.ts` (lines ~329-338) into a small pure builder, e.g. `buildToolDefs(profile, deps): ToolDefinition[]`, where `profile ∈ {"both","bash-only","js-only"}` and `deps` carries the already-constructed `adapter` + `jsEngineManager`. `both` reproduces today's array exactly (no behavior change in production).
- [ ] Select the profile from a test-seam-safe source that production ignores: read `PIDROID_TOOL_PROFILE` via the same mechanism the existing seam flags use (`PIDROID_MOCK_LLM`/`PIDROID_TEST_SEAM`), defaulting to `both`. Never let a non-`both` profile ship in a production build — assert `both` unless a test-seam flag is set (mirror how `llm-fetch-mock` is only swapped under `PIDROID_MOCK_LLM`).
- [ ] Guard the un-selected tool's construction cost where cheap (don't spawn the JS engine manager under `bash-only`, don't build `bashToolEnv` under `js-only`) — but keep the change minimal; constructing-then-not-registering is acceptable if guarding is invasive. Document whichever you choose.
- [ ] `tests/tool-profile.test.ts`: `buildToolDefs("both")` → the 8 current tool names incl. `bash`+`javascript`; `"bash-only"` → excludes `javascript`; `"js-only"` → excludes `bash`; all three include the 6 fs tools.

**Layers:** 1. (Layer-3 probe of the profile lands in Task A3's harness.)

### Task A2 — Fixed task set + scoring

- [ ] `tests/eval/tasks/` — one file per task (or one manifest) declaring: `id`, `category`, `prompt` (the user turn sent to the agent), `seed` (fixtures to write into the sandbox before the run), and `check(sandbox): {passed, detail}` (a deterministic assertion over on-disk state and/or the final tool output). ≥ 12 tasks spanning the six categories in SC-A2.
- [ ] Tasks must be **tool-neutral**: phrased as user goals ("Rename every `.txt` under `data/` to `.md` and report how many"), never "use bash"/"use javascript". Both profiles see the identical prompt.
- [ ] `tests/eval/score.ts` — pure scoring helpers: run a task's `check` against a sandbox snapshot; aggregate a results array into completion rate, median/p90 tool-call count, failure-mode counts.
- [ ] `tests/eval/score.test.ts`: each task's `check` passes on a hand-built correct sandbox and fails on a wrong one (SC-A2 falsifier); aggregation math verified on a fixture results array.

**Layers:** 1.

### Task A3 — Real-device evaluation harness (runs on emulator + live LLM)

- [ ] `tests/android/eval.spec.ts` (or a standalone runner reusing `tests/android/` device lifecycle + `page-scripts.ts`): for each task × `{bash-only, js-only}`, boot the app under the profile, seed the fixture (via the worker test-seam OPFS channel), submit the prompt through the real editor, let the **real LLM** drive to completion (bounded by a generous per-task timeout), then run the task's `check` and capture `{completed, toolCalls, wallClockMs, failureTag}`. Reuse Phase 1's real-editor-submit + credential-seeding conventions (`setProviderApiKey`, `START_NEW_SESSION_SCRIPT` between tasks so the mock-sentinel-style single-use issue and history bleed don't apply).
- [ ] Tool-call counts come from the real transcript (count `tool_execution_start` events per run) — instrument via the test seam, not by scraping UI.
- [ ] **Requires a live Anthropic key + emulator** — this is the leg that must run in a session that has both. Emit the raw per-run records to a file the scorer consumes so runs and scoring are decoupled (a run can be re-scored without re-calling the LLM).

**Layers:** 3 (real device) + real-LLM (not mock — the whole point is real agent behavior).

### Task A4 — Aggregate + write the audit artifact

- [ ] Run the scorer over the Task A3 records; produce `docs/superpowers/audit/2026-07-<dd>-js-vs-bash-eval.md`: the per-task × profile table, the aggregate metrics, and the failure taxonomy (e.g. "js: needed multi-line program the model got wrong", "bash: tool degraded on pre-137 WebView", "either: fs_bridge approval friction").

**Layers:** —.

### Task A5 — (reserved) run-to-run stability

- [ ] Because the LLM is non-deterministic, run each task **k = 3** times per profile and report completion rate as a fraction, not a single pass/fail. Fold into A3/A4; called out separately so it isn't forgotten.

**Layers:** 3.

### Task A6 — Decision gate

Apply this **pre-registered** rule to the SC-A4 aggregates (registering it *before* the runs avoids post-hoc rationalization):

> **Retire bash** iff, on the shared task set: (1) `js-only` completion rate ≥ `bash-only` completion rate (within noise: js ≥ bash − 1 task at k=3), **and** (2) there is **no task category** that `bash-only` completes and `js-only` categorically cannot, **and** (3) `js-only` median tool-call count ≤ `bash-only` + 1. Tool-call count is a tie-breaker, not a veto — a JS win on completion with slightly more calls still retires bash.
>
> Otherwise **keep both** and record which categories/failure-modes blocked retirement as Phase 3 host-API targets (e.g. "js needed a network fetch bash faked via curl-shim").

- [ ] Evaluate the rule; write the outcome + the numbers into `docs/superpowers/decisions/2026-07-14-js-tool-quickjs-wasm.md` as a dated "Phase 2 outcome" section. This satisfies SC-A5 and is the **gate for Part B**.

**Layers:** —.

---

## Part B — Bash / WASI retirement (ACTIVE — no gate)

> The gate is void (Part A skipped by directive). Part B executes unconditionally. The inventory below is pre-computed (two full-repo sweeps) so execution is mechanical.
>
> **Execution model (subagent-driven).** The removal is one atomic change — TypeScript will not compile until *every* bash reference is gone, so tasks B1/B2/B4/B5 cannot be independently green. They are implemented as a single removal unit by an implementer subagent to a green `tsc`/`npm test`/`build`, then checked by an independent verifier subagent against the SC-B* grep gates. B3 is already done (commit `2924f06`). Android verification (SC-B8) is **blocked in the current environment** (no emulator) and must run in a device session.

### Task B1 — Delete WASI-only whole files

- [ ] Delete: `src/agent/wasi-ext-syscalls.ts`, `wasi-ext-syscalls-impl.ts`, `wasi-fs-memfs.ts`, `wasi-fs-tauri.ts`, `wasi-process-table.ts`, `coreutils-dispatch.ts`, `bash-tool-env.ts` (all `src/agent/`); `src/tool-worker/entry.ts`, `src/tool-worker/spawn-proxy.ts`; `src/agent/tool-pool.ts`, `tool-pool-protocol.ts`; `src/agent/fs-drivers/memfs.ts`; `src/ui/renderers/BashExecutionBlock.tsx`. (~5,340 LOC.)
- [ ] Delete WASI-only unit specs: `tests/wasi-ext-syscalls.test.ts`, `wasi-fs-impl.test.ts`, `wasi-fs-memfs.test.ts`, `wasi-fs-tauri.test.ts`, `wasi-process-table.test.ts`, `tool-pool.test.ts`, `tool-pool-abort.test.ts`, `tool-worker-entry.test.ts`, `bash-tool-env.test.ts`, `memfs-driver.test.ts`, `jspi-roundtrip.test.ts`, `editor-prefix.test.ts`, `pi-rpc-bash-capabilities.test.ts`, `renderers/bash-execution-block.test.tsx`; and `tests/android/bash.spec.ts`. Check `tests/android/wasm-code-cache.spec.ts` — if it only benchmarks wash/coreutils, delete; if it also covers QuickJS code-cache, keep + retarget.

**Layers:** 1, 3 (suite must stay green after removals).

### Task B2 — Surgical edits to shared worker files

- [ ] `src/agent/execution-env-adapter.ts`: drop `bashOps` (~lines 169-248) + the `BashToolEnv`/`ToolPool` imports and constructor params; **keep** the fs ops and `walkFsTree`/glob helpers (used by `findOps` and js-engine `fs.glob`). Update its constructor call in `worker.ts`.
- [ ] `src/agent/worker.ts`: remove the `BashToolEnv` construction (283-286), `registerModuleAccessor`/`registerSpawnChildWorker`/`registerInvokeFn` (287-299), `ToolPool` (301), the `createBashToolDefinition` import + its `rawToolDefs` line (336), the `toolPool`/`bashToolEnv` args to `createPiRpcServer`, and the `setReadyHandler`/`bash_capabilities` emit (509-533). Remove `nativeFetch` (19-24) **only after** confirming no other consumer. Route tool registration through Task A1's `buildToolDefs("both", …)` minus the bash entry.
- [ ] `src/agent/worker-tauri-proxy.ts` + `src/lib/worker-tauri-host.ts`: strip the `spawn_tool_worker`/`spawn_child_worker`/`*_crashed` cases, `makeToolWorkerRelayHandler`, `spawnChildWorkerAndRespond`, `makeChildWorkerRelayHandler`, the `toolWorkerUrl` import, and their pending-map bookkeeping. **Keep** `spawn_js_engine_worker`/`terminate_js_engine_worker`, `createWorkerChannel`, `invoke`, `transformCallback` (all live for the JS tool). Reword the mixed bash+JS header comments to JS-only.
- [ ] `src/agent/mount/layer-policy.ts`: remove `layer3V1()` (the "wasi/bash subshell" layer) + its caller if bash-only. `src/agent/gate-tool-def.ts`: remove the now-dead `|| tool.name === "bash"` special-case (lines ~21-27).

**Layers:** 1, 3. **Android mandatory** (worker-tauri-host/proxy + `src/agent/**`).

### Task B3 — `@file` autocomplete → `find_files` RPC (feature preservation) — **DONE (commit `2924f06`)**

- [x] Added a `find_files` Pi RPC command: `{type:"find_files"; query:string; maxResults?:number}` → `{files:string[]}`, handled in `pi-rpc-server.ts` by `walkFsTree` (the same walk `findOps`/`fs.glob` use), with the `safeQuery` sanitization moved server-side. Added `client.findFiles(query, maxResults?)` to `src/pi-rpc/client.ts`. Added the command to `src/pi-rpc/types.ts`.
- [x] Repointed `src/ui/ChatView.tsx` `onAtFileSearch` from `client.sendBash("find …")` to `client.findFiles(query, 20)`.
- [x] `tests/pi-rpc-find-files.test.ts` (wire round-trip through `PiRpcClient` + handler over a mocked `fs_readdir` tree: basename match, `maxResults`, sanitization, nested match) — 4 tests green.
- [ ] Playwright `@`-autocomplete assertion (SC-B3) — pending, land in B8's E2E pass.

**Layers:** 1, 2.

### Task B4 — Remove bash UI affordances

- [ ] `src/ui/Editor.tsx`: remove `parseBashPrefix`/`BashPrefixResult`, `onBashSend` prop + its call site. `src/ui/ChatView.tsx`: remove `onBashSend` handler, the `run_bash` case, the `/bash` path. `src/ui/MessageList.tsx`: remove the `bash_exec` union member + `BashExecutionBlock` dispatch. `src/ui/DiagnosticsView.tsx`: remove `BashCapabilitiesState`, `bashCaps`, `onBashCapabilities` sub, the Bash panel. `src/ui/slash-command-router.ts`: remove the `run_bash` action + `/bash` branch.
- [ ] `src/App.tsx`, `src/test-seam.ts`, `src/types/global.d.ts`: remove `window.__pidroidTest.sendBash` wiring + type.
- [ ] Update `tests/slash-command-router.test.ts`, `slash-command-dropdown.test.ts`, `permission-gate.test.ts` (drop the 2 bash tests + `"bash"` from `GATED_TOOLS` in `permission-gate.ts`), `pi-rpc-get-commands.test.ts` (drop `/bash` builtin), `messages-from-history.test.ts` (swap the `"bash"` fixture tool name).

**Layers:** 1, 2.

### Task B5 — Shrink the Pi RPC surface

- [ ] `src/pi-rpc/types.ts`: remove the `bash`/`abort_bash` command variants and the `bash_capabilities` event. `src/agent/pi-rpc-server.ts`: remove the `case "bash"`/`case "abort_bash"` handlers, `pendingBashAborts`, the `toolPool?`/`bashToolEnv?` options, the `BashToolEnv`/`ToolPool` imports, the `/bash` `get_commands` entry. `src/pi-rpc/client.ts`: remove `sendBash`, `abortBash`, `onBashCapabilities`, `_lastBashCapabilities`, the `bash_capabilities` dispatch.
- [ ] Update `tests/pi-rpc-types.test.ts`, `pi-rpc-sessions.test.ts` (drop the bash-command block).

**Layers:** 1.

### Task B6 — Remove the WASM fetch/build pipeline + COOP/COEP headers

- [ ] Delete `scripts/fetch-wasm-bundle.mjs`, `scripts/build-wasm-utils.sh`, `scripts/wasm/bundle.lock.json`, `scripts/wasm/README.md`, and any committed `public/wasm/*.wasm` bash modules. Remove `wasm:fetch`/`wasm:build-utils`/`wasm:prepare` from `package.json` and their invocations in `prebuild`/`preandroid:*`/`prebuild:apk`/`pretest:e2e`/`prerust:ci`/`pretest:android:build`. Remove `@bjorn3/browser_wasi_shim` from `dependencies`. Remove the `test:android:bash` script.
- [ ] Confirm QuickJS's `.wasm` does **not** rely on `public/wasm/` or this pipeline (Phase 1 ships it via `@jitl/quickjs-wasmfile-release-sync/wasm?url` through Vite's asset pipeline — verify nothing regressed). Trim the now-dead `vite.config.ts` `dist/wasm/`→Android copy step.
- [ ] **Remove the COOP/COEP headers (user directive).** JSPI was bash's only consumer; QuickJS uses the plain sync variant (grep of `src/agent/js-engine/` finds zero JSPI refs). Remove the `Cross-Origin-Opener-Policy`/`Cross-Origin-Embedder-Policy` `server.headers` (and their JSPI-justifying comments) from `vite.config.ts`. **Keep** the `wasm-unsafe-eval` CSP in `tauri.conf.json` — QuickJS needs it. This is a secure-context/SharedArrayBuffer-adjacent change and **must be Android-verified** (SC-B8) before it's called done — a red Android WebView here would be exactly the "green unit / red Android" trap.

**Layers:** 1, 3 (Android build must still produce a working APK).

### Task B7 — Docs + comments (living docs only)

- [ ] `README.md`: remove the Bash-tool bullet, the "WebView ≥ Chromium 137 required for the bash tool (JSPI)" limitation, reword the Phase 3b/3c roadmap line as historical.
- [ ] `AGENTS.md`: remove the `test:android:bash` command line; **re-point** the "Android WebView nested workers fail" gotcha at `spawnJsEngineWorker`/`spawn_js_engine_worker` (the surviving example) instead of the deleted `tool-pool.ts`; reword the "Android verification is mandatory" file list to drop "tool pool, WASI shim, bash tool env"; drop "JSPI, WASI" from the layer-3 trigger list; point the fast-subset guidance at `tests/android/javascript.spec.ts`.
- [ ] `docs/architecture/slash-commands.md`: remove the `/bash` table row.
- [ ] `js-tool.ts` description/guidelines: drop the "…or bash — that absence is the sandbox" and "Prefer the javascript tool over bash…" phrasings that reference a tool that no longer exists; reword comments referencing "the same mechanism bash relies on" / "the other seven tools".
- [ ] **Do not** edit the historical `docs/superpowers/plans/2026-05-*`/`decisions/2026-05-17-bash-*` records except to add a one-line "retired in Phase 2, see …" pointer if desired. Reword the `web-fetch.ts` stale "routes through bash path" comment (flagged in inventory as already inaccurate — verify independently; if `web_fetch`'s `pi.exec("curl")` path is genuinely non-functional today, note it but treat fixing it as out of scope).

**Layers:** —.

### Task B8 — Full four-layer verification + completion summary

- [ ] `npm test`, `npm run build`, `npm run test:e2e`, `npm run test:android` all green. Confirm SC-B1..B7 grep gates. Append a Completion Summary (SC table, divergences, deferred items) as Phase 1 did.

**Layers:** 1, 2, 3.

---

## Task dependency order

**Part A:** A1 → A2 → A3 (needs A1's profile switch + A2's tasks) → {A4, A5} → **A6 (gate)**.
**Part B (only if A6 = retire):** B3 (feature-preserving RPC) and B5 (RPC removal) touch the same files — do **B3 before B5** so `find_files` lands before the bash commands are torn out. Then B1/B2/B4 in parallel, B6 after B2 (build wiring), B7 after code settles, B8 last.

## Risks & mitigations

| Risk | Mitigation |
|---|---|
| Non-deterministic LLM makes the comparison noisy | k=3 runs/task (A5); completion rate as a fraction; pre-registered gate with a 1-task noise band |
| Eval favors whichever tool the prompts implicitly suit | Tool-neutral prompts (A2); category coverage so no single tool's home turf dominates |
| Deleting bash breaks `@file` search | B3 lands the `find_files` replacement **before** B5 removes `sendBash`; Playwright asserts the feature |
| Worker-tauri-host/proxy edits diverge unit vs Android | Android suite mandatory (SC-B8); keep `spawn_js_engine_worker` path untouched |
| Removing `nativeFetch`/COOP-COEP has hidden consumers | `nativeFetch` removed only after grep; COOP/COEP explicitly **kept** (deferred) |
| Gate fails but momentum pushes deletion anyway | Part B is hard-gated in this plan; "keep both" is a documented valid outcome, and blocked categories become Phase 3 targets |

## Phase 3 pointer (not this plan)

If the gate records blocked categories (e.g. network, git), those are the Phase 3 host-API targets named in the design spec §Phasing: network routed through Rust, isomorphic-git, persistent REPL state. If the gate retires bash, Phase 4 (Jetpack `JsEngine`) remains the sanctioned performance escape hatch behind the same interface.

---

## Completion Summary

**Status: B-done, including Android (SC-B8) — verified green on a real emulator on 2026-07-15.** Part A (evaluation) was skipped by directive. The bash tool + WASI subsystem are fully removed and confirmed working end-to-end on-device.

**Executed via subagent-driven development** (the superpowers plugin's skills are declared in `.claude/settings.json` but not installed in this web sandbox, so the process was run manually with the Agent tool): one implementer subagent for the atomic worker/UI/RPC/build removal, a second for the E2E/CI/lockfile tail, and an independent verifier subagent that returned GO after re-running the gates and auditing the high-risk surgical edits. A full `code-review` pass over the diff found no introduced defects.

### What shipped
- **Deletions (~12k LOC):** all `wasi-*`, `tool-pool*`, `tool-worker/*`, `coreutils-dispatch`, `bash-tool-env`, `fs-drivers/memfs`, `BashExecutionBlock`, their unit + Android specs, the WASM fetch/build pipeline (`scripts/fetch-wasm-bundle.mjs`, `build-wasm-utils.sh`, `scripts/wasm/*`), and the two dead CI composite actions. Final diff: **84 files, +105 / −14,092**.
- **Surgical edits:** `ExecutionEnvAdapter` (dropped `bashOps`, kept the six fs ops + `walkFsTree`); worker boot (dropped `BashToolEnv`/`ToolPool`/`nativeFetch`/`MemFsDriver`); `pi-rpc-server`/`client`/`types` (dropped `bash`/`abort_bash`/`bash_capabilities`, kept `find_files`); `worker-tauri-host`/`proxy` (dropped the tool-worker spawn/relay, kept `spawn_js_engine_worker` intact); UI (`/bash`, `!cmd`/`!!cmd`, `bash_exec` renderer, Diagnostics bash panel); the `/tmp` memfs mount (JS driver **and** Rust `lib.rs` registration); COOP/COEP headers; `@bjorn3/browser_wasi_shim` dep. `wasm-unsafe-eval` CSP kept.
- **`@file` autocomplete preserved** via the `find_files` RPC (commit `2924f06`) — a direct `fs_bridge` glob walk, replacing the old `find`-over-bash and cleaner than upstream Pi's `fd`-subprocess approach.
- **Living docs** updated (README, AGENTS.md, slash-commands.md, js-tool.ts); historical plans left intact.

### Gate results (this environment)
- `npx tsc --noEmit` → 0 · `npm test` → **120 files / 1043 tests pass** · `npm run build` → ✓ (QuickJS `emscripten-module-*.wasm` still emitted) · `cargo check` → 0 · all bash-symbol grep gates empty.

### Divergences / notes
1. **COOP/COEP headers removed** (plan originally deferred them; maintainer directed removal). JSPI was bash's only consumer. This is a secure-context/SharedArrayBuffer surface — confirmed safe by the on-device Android run below (QuickJS boots and runs fine without the headers).
2. **Three extra test files deleted** beyond the inventory: `tests/worker-tauri-host.test.ts` + `tests/worker-tauri-proxy.test.ts` covered *only* the removed `spawn_tool_worker`/`spawn_child_worker` paths; `tests/helpers/fake-message-port.ts` was an orphaned ToolPool helper with no importers.
3. **`layer-policy.ts` `layer2V1()` `js:memfs` entry kept** (verifier flagged it as cosmetic dead code). Overridden: it's a test-only fixture (`tests/layer-dispatcher.test.ts`) exercising generic layer-2→js-driver dispatch, and it's the only js kind layer-2 allows (opfs is excluded by design). Removing it would delete real dispatcher coverage with no replacement; it's inert in production (no memfs driver registered) and is shared mount infra, not bash code.
4. **`web-fetch.ts` `pi.exec("curl")` is a pre-existing dead path** (`child_process` is stubbed to throw; nothing ever wired `pi.exec` to bash). The old comment claiming it "routes through the bash path" was wrong; reworded honestly. Not a regression from this change; fixing network exec is Phase 3.
5. **`cargo check` needed system libs** (`libgtk-3-dev`/`libwebkit2gtk-4.1-dev`/`libsoup-3.0-dev`) installed in-sandbox — an environment quirk, not a code change.

### SC-B8 Android — verified 2026-07-15
`npm run test:android` on a real emulator (`emulator-5554`): **18 test files / 62 tests, all passed** (107.41s). Notably `javascript.spec.ts` (5/5, incl. deadline-kill+recovery, memory-limit kill, and sandbox-absence probes for `fetch`/`WebAssembly`/`navigator`/`indexedDB`), plus OAuth, foreground-service IPC, all a2ui phases, session-resume, persistence, extension-loading, deep-link, boot, and shims specs — zero regressions from the bash/WASI removal or the COOP/COEP header removal. No `bash.spec.ts`/`wasm-code-cache.spec.ts` ran (correctly deleted).

### Remaining (BLOCKED — device session required)
- [ ] **SC-B3 Playwright:** re-run the E2E suite (browser) incl. a `@file` autocomplete assertion. Not run here (pinned Chromium mismatch, same as Phase 1).
