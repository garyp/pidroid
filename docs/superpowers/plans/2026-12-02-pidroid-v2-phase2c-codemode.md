# PiDroid v2 Phase 2c (Codemode) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The model can chain tools with one `codemode` script. Scripts run on a native QuickJS VM off the agent thread, survive a process kill by upstream's deterministic replay, and ask for every capability through the in-chat card, with the nested call parked.

**Architecture:**

- **Upstream host side, unchanged.** Pi Durable's `createCodemodeExtension` provides the tool, the journal, replay and the prompt section. It runs with pi-codemode's `RemoteCodemodeSandbox`, whose `remote` is a PiDroid `CodemodeRemote` adapter. This is option A′ from the overview.
- **The adapter's other end is Rust.** It is a port of upstream's `serveCodemodeRemote` (buffering and flushing) and of `vm.js` (`startVm`). It drives a fresh rquickjs runtime on its own `pidroid-codemode` thread. That runtime evaluates upstream's own `PRELUDE_SOURCE`, and its only native function is the prelude's `bridge`.
- **Deterministic mode.** quickjs-wasi gets it from WASI hooks. PiDroid gets it from intrinsics without `WeakRef` and a small determinism layer evaluated before the prelude: the virtual clock, seeded `Math.random`, and UTC.
- **Nested calls.** Each one goes through Durable's `executeTool`, so it runs the `ToolTask` hooks, PiDroid's approvals gate included. The broker's "nested calls never park" rule is removed. A nested call that needs the user parks on its own card, and the script waits for it. The card shows under the codemode row.
- **The spike comes first.** Task 1 checks that this works on native QuickJS before anything else is built.

**Tech Stack:**
- Pi Durable, pi-codemode, pi-ai, pi-schema and chord 1.7.0. They are pinned, and 1.7.0 is the latest on npm (checked 2026-12-02).
- rquickjs 0.14.0 (bundles quickjs-ng 0.16.2);
- Rust 1.97.0;
- Flutter 3.50.1 and frb 2.13.0.

**No new dependencies.** `@earendil-works/pi-codemode` is already installed as pi-durable's dependency (`pi-durable/package.json` L169). It becomes a direct pin at 1.7.0 so the bundle can import `/portable`.

**Spec:** [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md):
- §7.8: the sandbox runtime, the A/B table, the entry criteria and "Codemode defaults";
- §7.3: steps 1–7 and the approval path;
- §6.3: `SandboxRuntime`;
- §10 targets.

**Inputs:**
- the [Phase 2 overview](2026-11-28-pidroid-v2-phase2-overview.md) §2c;
- [2a Owner questions](2026-11-28-pidroid-v2-phase2a-extension-loader.md#owner-questions), item 5: "spike A′ first; prefer it over option B if deterministic replay works on native QuickJS";
- the [2b plan](2026-12-01-pidroid-v2-phase2b-sandbox-tests.md) and the [2b rulings](2026-12-01-pidroid-v2-phase2b-rulings.md) "Notes for plan 2c";
- the [single-path approvals plan](2026-12-02-pidroid-v2-single-path-approvals.md) and its owner answers;
- the [UX batch rulings](2026-12-02-pidroid-v2-ux-batch-rulings.md): owner 2026-12-02, "approvals go through one path";
- `CLAUDE.md`.

## Upstream cross-check (2026-12-02)

**Versions.** Checked on npm on 2026-12-02 with `npm view <pkg> version`: pi-durable, pi-codemode, pi-ai and pi-coding-agent are all **1.7.0**, published 2026-11-27. That is exactly what `runtime-js/node_modules` holds, so there was no newer tarball to fetch.

**Upstream tests and examples** are not in the npm packages. They were read from the pi repository at `cf8c2dc` (main, 2026-12-02), using a sparse clone in the session scratchpad. pi-coding-agent 1.7.0 was unpacked with `npm pack` for its codemode extension and docs.

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Durable codemode tool | pi-durable 1.7.0 `dist/codemode/codemode.d.ts` L1–36 (header), L157–166 (`CodemodeToolOptions`); `codemode.js` L70–71 (`callers: ["model"]`, `replay: "safe"`), L211 (seed from `crypto.getRandomValues`), L264 (`sandbox.start`), L409 (`checkFingerprint`), L642 (`executeTool(call.name, args, context, { key: \`c${call.id}\` })`); README L456–469 "Code Mode" | Durable needs one `CodemodeSandboxBase`. It journals every delivered result before delivering it. After a restart it reruns the script and reattaches nested calls by key. It refuses to replay when the fingerprint, `CODEMODE_MODULE_VERSION` (2) or the deadline changed, or when the script diverges. Its docs are `pi.codemode.run`, `pi.codemode.journal` (task-scoped) and `pi.codemode.store` (conversation-scoped). | Tasks 3, 6 |
| Nested calls and hooks | `dist/harness/types.d.ts` L290–330 (`executeTool`: "runs the `ToolTask` hooks (which see `call.parent`)"; "Awaiting a nested call holds this call's invocation … also while it is parked"), L1086–1092 (`ToolHookCall.parent`), L1099–1108 (`beforeTool` … "A `sleep` parks the call before it runs"); README L368 | **This is the upstream mechanism for nested approvals.** A codemode script's call is an ordinary nested tool task: PiDroid's `beforeTool` gate sees it, can park it on `ApprovalSignal`, and the script's `await` waits for it. Nothing new is needed on the JS side. Only the broker's `nested → Required` rule stands in the way. | Task 4 |
| Remote protocol | pi-codemode 1.7.0 `dist/runtime/remote.d.ts` L1–40 (protocol doc), L45–68 (`CodemodeRemoteRequest`, `CodemodeRemoteExchange`, `CodemodeRemote`), L91 (`serveCodemodeRemote`); `remote.js` L5–6 (`FLUSH_ITEMS` 1000, `FLUSH_CHARS` 1 MiB), L12–100 (serve loop: `call`/`idle` sent at once, `started` buffered, terminal ends); `protocol.d.ts` L12–36 (`VmStartData`), L48–92 (`WorkerToHostMessage`), L93–107 (`HostToWorkerMessage`) | Each execution is one `remote.execute(request, exchange)` call with plain-data messages. Upstream's serve side needs a quickjs-wasi module, so PiDroid ports it to Rust (2b rulings, "Notes for plan 2c"). | Task 2 |
| VM and deterministic mode | `dist/runtime/vm.js` L1–40 (contract), L44 (`DETERMINISTIC_VERSION = 1`), L56–65 (`prng`, mulberry32), L67–95 (WASI clock: `startedAt`, then each result's `now`, never backwards; `random_get` from the seed), L118 (`JOBS_PER_POLL = 50`), L132–140 (`QuickJS.create`: `timezoneOffset: 0`, `Intrinsics.ALL & ~WEAK_REF`), L214–256 (`bridge`), L258 (prelude call), L262–268 (fingerprint: engine versions, prelude hash, deterministic version, stack, heap, budget), L274 (`(async (tools, console) => {code\n})`); `inline.js` L3 (`DEFAULT_INTERRUPT_BUDGET = 100_000`), L17–30 (the budget counts polls over the whole execution); README L216–219 (interrupt budget), L314–343 "Deterministic runs" | quickjs-wasi implements determinism with WASI hooks and a `timezoneOffset` option. Native quickjs-ng has neither: `Math.random` is seeded from `js__gettimeofday_us` (rquickjs-sys 0.14.0 `quickjs/quickjs.c` L2884), and local time uses the process timezone (`getTimezoneOffset` → `localtime_r`, L49093–49135). PiDroid must therefore build the clock, randomness and UTC in JS before the prelude freezes the built-ins. | Task 1 |
| rquickjs | rquickjs-core 0.14.0 `runtime/base.rs` L71 (`new_with_alloc`), L124 (`set_interrupt_handler`), L167 (`set_max_stack_size`), L208/L216 (`is_job_pending`, `execute_pending_job` runs **one** job); `context/builder.rs` L76–77 (`WeakRef` intrinsic, which adds `FinalizationRegistry` too: quickjs.c L63275) | The synchronous `Runtime` gives the job-by-job drain with interrupt polls that `vm.js` L119–130 needs. A custom intrinsic tuple without `WeakRef` (and without `Performance`, which the layer replaces) works. quickjs-ng polls the interrupt handler every 10,000 opcode ticks (`JS_INTERRUPT_COUNTER_INIT`, quickjs.c L556). | Task 1 |
| Conformance tests upstream | pi repo `packages/codemode/test/deterministic.test.ts` L108–386 (run on both backends; L148 "runs in UTC whatever the host's timezone, and without WeakRef or FinalizationRegistry"); `portable.test.ts` L60–130 (`RemoteCodemodeSandbox`); `packages/durable/test/codemode.test.ts` L214 (resume without rerunning finished calls), L261 (clock and randomness across a restart), L474 (closing the sandbox is not an outcome), L822 (fingerprint change refused) | PiDroid ports these cases, not a test design of its own (Tasks 1, 2, 6). | Tasks 1, 2, 6 |
| "Default way to chain" | pi-coding-agent 1.7.0 `dist/extensions/codemode/tool.js` L41–46: guideline "Use codemode to batch independent tool calls (Promise.allSettled), chain them, or filter large output, instead of many separate calls."; `docs/settings.md` L46 (`codemode.mode` `on`/`only`, default `on`) | Durable's extension has no such guideline, so PiDroid adds upstream's text as a prompt section. PiDroid keeps upstream's default `on`: other tools stay declared. | Task 3 |
| Tool view | pi-coding-agent 1.7.0 `dist/extensions/codemode/renderer.js` L1–7 ("the result lists the nested tool calls with their status as they run … Nested calls are not separate tool rows"); Durable `CodemodeToolDetails` (`codemode.d.ts` L126–148), `NestedToolSlot` (`dist/harness/live.d.ts` L32–48); A2UI `ChildList` template `{componentId, path}` (`@a2ui/web_core` `src/types/common-types.d.ts` L944–954) | PiDroid's view is a list of the script's calls with their status, running and final, in one codemode row. | Task 5 |
| Concurrency and limits | pi-coding-agent 1.7.0 `docs/codemode.md` "Limits": at most two workers, 60 s admission, 256 MB VM | PiDroid uses two VMs and 60 s admission. The VM gets 64 MiB (a phone; see Caps). | Tasks 2, 7 |

**Version notes.** Nothing newer than 1.7.0 exists. pi-coding-agent 1.7.0's `docs/codemode.md` differs from the 1.6.1 copy PiDroid adapted in only three places: the models link, `ImagesOptions`, and a Bun note. None of them applies to PiDroid's text after Task 7.

**What upstream has no equivalent for, so PiDroid builds it:**
- the native VM driver, ported from `vm.js`;
- the determinism layer, because quickjs-wasi's WASI hooks have no native counterpart;
- the Rust serve loop, ported from `remote.js`;
- the `CodemodeRemote` adapter over host calls.

Everything above that layer is upstream's.

## Scope decisions (made while writing this plan)

- **Nested calls park on the card.** This supersedes spec §7.3 step 7's last sentence ("Nested calls inside codemode fail the same way"), 1a ruling B1's `required` for nested asks, and the overview's "never park" line. The owner's 2026-12-02 single-path ruling covers every tool call. The upstream mechanism is the `beforeTool` sleep on nested calls (cross-check row 2). A deny answer still holds for nested calls (B1's deny half is unchanged).
- **`models: false`.** PiDroid's only provider is Anthropic (`harness-adapter.ts` L225), which offers no classifier or image models. `models.*` would list nothing that runs. Its calls would also be paid nested calls with no card. Task 7 drops the Models section from the agent doc.
- **`codemode.mode` stays "on"** (upstream's default). The model keeps every tool and gets upstream's guideline. Every PiDroid model is a cloud model today, so codemode is installed for every boot. The one `isLocal` check waits for Phase 3 (spec §7.8).
- **The VM is not a `SandboxRuntime` job.** `QuickJsSandbox` runs "load a module, call an export" on the async actor, with shims and a module loader. The VM needs vm.js's job-by-job drain, a bare global object and no loader. It reuses 2b's pieces (`CappedAllocator`, a fresh engine per run, its own thread, no host table) on rquickjs's synchronous `Runtime`. That meets spec §6.3's `SandboxRuntime` description ("run a script with given tool proxies, heap and CPU limits, on its own thread").
- **No stored-format change in PiDroid.** The `policy.db` approvals table, the grants and the VFS layout are unchanged. Codemode's journal lives in Durable's own documents. So no version bump and no migration code.

## Global Constraints

- The Global Constraints of plans 1a through the single-path approvals plan still apply, among them:
  - exact pins;
  - build Rust from `core/`;
  - no real API keys in tests (`test-key` against loopback mocks);
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools;
  - frb API without data enums or `u64`;
  - trusted UI rules;
  - commits by explicit path, never `git add -A`, only on branch `claude/fervent-cannon-lvas0s`;
  - run `scripts/test.sh` before each commit.
- **Rust is the only security boundary.**
  - The VM's only native function is `bridge`. It has no host table, no module loader, no shims, no timers, no `fetch` and no VFS.
  - Every capability of a nested call is decided by `Broker::gate` and again by `Broker::authorize` at the host call.
  - Secrets never enter JS: the VM gets no secrets, and model calls stay in the agent runtime.
- **One approval path.** A nested call that needs the user gets the same in-chat card, parked on `ApprovalSignal`. Its notification, Inbox list, delivery at boot and cancel-on-end all work as before. No Inbox notice is added for it.
- **No migration code** (CLAUDE.md). This plan changes no stored format (Scope decisions).
- **Upstream first.** Use the Durable codemode extension, `RemoteCodemodeSandbox` and the upstream prelude unmodified, and cite upstream files. A failed spike stops the plan (Task 1).

### Caps and values

| What | Value |
|---|---|
| VM heap (`CODEMODE_HEAP_BYTES`) | 64 MiB; a request may ask for less, never more (as `serveCodemodeRemote`'s `maxMemoryLimitBytes`) |
| VM stack guard (`CODEMODE_STACK_BYTES`), thread stack | 1 MiB, on a 4 MiB `pidroid-codemode` thread |
| Interrupt budget (`CODEMODE_INTERRUPT_BUDGET`) | Measured in Task 1: polls per second of `for(;;){}` on the run.cloud emulator, times 10, rounded down to 10,000s. Recorded in "Spike record". Requests may ask for less. |
| Concurrent VMs (`MAX_CODEMODE_VMS`) | 2. Admission waits up to 60 s in arrival order, then fails `no free codemode worker within 60 s` (kind `sandbox`). |
| Remote flush | at 1,000 buffered outputs or 1 MiB of text (`remote.js` L5–6) |
| One message from JS (`codemode_reply`) | 4 MiB JSON. Larger is refused and the run is stopped (`kind: "sandbox"`). |
| Fingerprint | `pidroid-native rquickjs 0.14.0, quickjs-ng <QJS_VERSION>, prelude <fnv1a8>, layer <fnv1a8>, deterministic 1, stack <bytes>, heap <bytes>, budget <n>` |
| `PIDROID_DETERMINISTIC_VERSION` | 1. Bump it when the layer changes what a script observes. |

### Copy (exact)

| Where | Text |
|---|---|
| Prompt section `codemode_guideline` | `Use codemode to batch independent tool calls (Promise.allSettled), chain them, or filter large output, instead of many separate calls.` (pi-coding-agent 1.7.0 `tool.js` L44) |
| Tool view `codemode`, `displayName` | `Run script` |
| Tool view `summary` | `{details.callSummary}` (Task 5: `"<n> tool calls"`, or `"1 tool call"`) |
| `agent-docs/docs/codemode.md` header line 1 | `> Adapted from the pi-coding-agent 1.7.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).` |
| agent doc, new paragraph at the end of "Call tools" | `A call that needs the user's approval waits for it: the approval card appears in the chat under the codemode call, and the script's await resolves once the user answers. A denied call rejects with an Error whose message starts with CapabilityDenied. Scripts keep running while they wait, and a script that waits on a card resumes where it was if PiDroid restarts.` |

## Review Focus

1. **A script fans out calls that each need a card**, such as `Promise.allSettled` over 20 `web_fetch` calls to 20 sites. Expected:
   - each nested call shows its own card under the one codemode row;
   - answering one runs only that call;
   - a call past the pending cap (`MAX_PENDING` 100) rejects in the script with `CapabilityRequired`, and no Inbox notice is added.
   - Tests: Task 4 `fan_out_nested_calls_each_park`; Task 5 `nested_approvals_attach_to_codemode_row`.
2. **Deny or Stop while a nested call waits.**
   - Deny: the script's `await` rejects with `CapabilityDenied: Denied by the user: …`, and a script that catches it goes on.
   - Stop: the codemode call ends aborted, the card leaves, the VM thread exits, and no notice is added.
   - Tests: Task 4 `nested_deny_rejects_in_script`; Task 6 `stop_while_nested_parked_ends_vm_and_card`.
3. **The process dies while a nested call waits on a card, or while a nested call runs.**
   - After the restart, the script replays.
   - A tool that finished before the kill does not run again.
   - The answer given while PiDroid was stopped is delivered at boot, and the script then finishes.
   - Tests: Task 6 `kill_while_parked_replays_after_answer`, `kill_mid_call_does_not_rerun_finished_calls`.
4. **The device's clock or timezone changes between the first run and the replay.** The replayed script sees the same `Date` values, the same `Math.random()` sequence and UTC, and makes the same calls.
   - Tests: Task 1 `layer_is_timezone_independent` (child processes with `TZ=Asia/Tokyo` and `TZ=America/New_York` against `TZ=UTC`); Task 6 `replay_keeps_clock_and_randomness`.
5. **A hostile script.** It probes `globalThis` for host functions, calls `import()`, reaches the real `Date` through prototypes or `Reflect.construct`, recurses deeply, allocates without bound, prints in a loop, or spins.
   - It reaches nothing but `tools` and the prelude's globals.
   - `import()` rejects, recursion is a catchable `RangeError`, allocation fails `InternalError: out of memory`, and output stops at upstream's `MAX_OUTPUT_CHARS`.
   - A spin ends at the budget while the agent keeps answering.
   - Tests: Task 1 `script_reaches_nothing_but_the_bridge`, `real_date_unreachable`; Task 6 `agent_stays_responsive_while_script_spins`.

---

## File structure

**`core/pidroid-core/src/`:**

| Path | Change |
|---|---|
| `runtime/codemode_vm.rs` (new) | `VmStart`, `VmMessage`, `VmReply`, `VmLimits`, `VmSession`, `spawn_vm`, `fingerprint`, constants |
| `runtime/codemode_layer.js` (new) | the determinism layer (JS evaluated before the prelude) |
| `runtime/quickjs.rs`, `runtime/mod.rs` | `CappedAllocator` made `pub(super)`; re-exports |
| `codemode.rs` (new) | `CodemodeHost` (VM slots, run registry, serve loop) and its `host_fns` |
| `agent.rs` | installs `CodemodeHost::host_fns`; `AgentConfig.codemode_budget` (test-hooks only) |
| `broker/approvals.rs` | `gate` loses `nested`; nested asks park |
| `ui/api/types.rs`, `ui/conversation.rs` (feed parse) | `UiSlot.nested_task_ids` |
| `jni/debug.rs` | ops `codemodeProbe`, `debugCountValue` |
| `build.rs`, `lib.rs` | `PIDROID_CODEMODE_PRELUDE` from `runtime-js/dist/codemode-prelude.js` |

**runtime-js:**
- `package.json` (pin `@earendil-works/pi-codemode` 1.7.0);
- `build.mjs` (writes `dist/codemode-prelude.js` from `node_modules/@earendil-works/pi-codemode/dist/runtime/prelude-source.js`'s `PRELUDE_SOURCE`, plus its 1.7.0 check);
- `src/builtins/codemode/{index.ts,package.json}` (new);
- `src/harness-adapter.ts` (install; `debug_count` in `DebugTools`; sandbox close before Harness close);
- `src/approvals.ts`, `src/builtins/approvals/index.ts`, `src/builtins/web-fetch/index.ts` (no `nested`);
- `src/ui-feed.ts` (nested slots, `isParked`);
- `src/conformance.ts` (codemode cases);
- `agent-docs/docs/codemode.md`.

**ui:**
- `lib/conversation/overlay.dart` (nested approvals attach);
- `lib/conversation/tool_view.dart` (icon `code`);
- `test/overlay_test.dart`, `test/tool_view_test.dart`;
- `integration_test/app_test.dart` (J24).

**Android, scripts, docs:**
- `ui/android/app/src/debug/java/app/pidroid/debug/{SelfTest.kt,MockServer.kt}`;
- `ui/android/README.md` (Pixel item 37);
- `scripts/emulator-selftest.sh`;
- `docs/testing/user-journeys.md` (J24, J25);
- spec §7.3 step 7 and §7.8 (Task 7).

**Tests:**
- `core/pidroid-core/tests/codemode_vm.rs`;
- `tests/codemode.rs`;
- `tests/codemode_conformance.rs`;
- `tests/broker.rs` and `tests/approvals.rs` (changed cases).

---

### Task 1: Spike: the upstream prelude on a native deterministic VM (decides A′ or B)

**Purpose.** Show that upstream's VM half can run on native QuickJS with upstream's deterministic semantics. If it can, A′ stands and this code is kept. If it cannot, the plan stops here.

**Pass criteria (all must hold; record each in "Spike record"):**

- **P1. The prelude runs unmodified.** `PRELUDE_SOURCE` from pi-codemode 1.7.0, byte-identical with its FNV-1a hash recorded, evaluates on rquickjs 0.14.0 (quickjs-ng 0.16.2). It runs scripts through `bridge` exactly as `vm.js` L214–284 does.
- **P2. Upstream's deterministic cases pass.** Every case of upstream `deterministic.test.ts` L108–366 passes against `spawn_vm`, ported to Rust and listed in Step 1. The exception is L386, "reads the real clock", which tests the non-deterministic `execute()` mode.
- **P3. Timezone independence.** A probe script prints every `Date` behaviour in the probe table (Step 1). Its output under `TZ=Asia/Tokyo` and under `TZ=America/New_York` equals the output of the same probe on a **plain** rquickjs context under `TZ=UTC`.
- **P4. Nothing is left un-virtualized.**
  - `WeakRef` and `FinalizationRegistry` are undefined.
  - `Date.now()`, `new Date()`, `performance.now()` and `Math.random()` follow the virtual clock and the seed.
  - No path reaches a real clock or real randomness: `Object.getPrototypeOf(new Date()).constructor`, `Reflect.construct(Date, [])`, `Date.prototype.constructor`, `new (Date.bind())()`, and `Function("return Date")()`.
- **P5. Limits.**
  - `for(;;){}` and `while (true) await null` end with the budget (a timeout failure naming `interrupt budget`).
  - Two runs of the same spin stop after the same number of polls.
  - A stop flag ends a computing VM within 50 ms.
  - A heap bomb fails inside the script with `InternalError: out of memory`.
  - Recursion 100,000 deep is a catchable `RangeError`.

**Fail paths:**
- If P1 fails (the prelude needs changes to run natively), A′ is out. Write the option-B plan: PiDroid's own prelude and `CodemodeSandboxBase` on the same VM.
- If P2–P4 cannot be met, no native option replays correctly. Write the plan for the spec's fallback, option A (upstream VM on a Wasm interpreter).
- Either way, stop after recording, tell the owner, and do not start Task 2.
- P5 failures are tuning, not a stop.

**Files:**
- Create:
  - `core/pidroid-core/src/runtime/codemode_vm.rs`;
  - `core/pidroid-core/src/runtime/codemode_layer.js`;
  - `core/pidroid-core/tests/codemode_vm.rs`.
- Modify:
  - `core/pidroid-core/src/runtime/{mod,quickjs}.rs`;
  - `core/pidroid-core/build.rs`;
  - `runtime-js/build.mjs`;
  - `runtime-js/package.json`;
  - this plan ("Spike record").

**Interfaces:**

- **Produces** (`crate::runtime::codemode_vm`):
  - The data types, serde camelCase and byte-for-byte the upstream JSON of `protocol.d.ts`:
    - `pub struct VmStart { pub code: String, pub tools: Vec<VmTool>, pub globals: Vec<VmGlobal>, pub memory_limit_bytes: Option<usize>, pub store: BTreeMap<String, String>, pub deterministic: Option<Deterministic> }` is `VmStartData`;
    - `VmTool { name, js_name, description }`, `VmGlobal { name, spread }` and `Deterministic { started_at: f64, seed: u32 }`.
  - `pub enum VmMessage { Call { id: u32, target: String, name: String, args: Option<String> }, Output { item: serde_json::Value }, Done { ok: bool, value: Option<String>, writes: Option<String>, error: Option<String>, during: Option<During> }, Crash { message: String }, Started { fingerprint: String }, Idle { seq: u32, issued: u32 } }` is `WorkerToHostMessage`, tagged by `type`.
  - `pub struct VmReply { pub id: u32, pub ok: bool, pub payload: Option<String>, pub seq: Option<u32>, pub now: Option<f64>, pub properties: Option<String> }` is `HostToWorkerMessage`.
  - The rest of the VM API:
    - `pub struct VmLimits { pub interrupt_budget: u64, pub heap_bytes: usize, pub stack_bytes: usize }`;
    - `pub fn spawn_vm(start: VmStart, limits: VmLimits, post: Box<dyn FnMut(VmMessage) + Send>) -> Result<VmSession, String>`;
    - `VmSession::deliver(&self, VmReply)`, `VmSession::stop(&self)` (sets the stop flag, then disposes), and `Drop` = `stop`;
    - `pub fn fingerprint(limits: &VmLimits) -> String`;
    - constants `CODEMODE_HEAP_BYTES`, `CODEMODE_STACK_BYTES`, `CODEMODE_INTERRUPT_BUDGET`, `PIDROID_DETERMINISTIC_VERSION`.
- **Consumes:**
  - `CappedAllocator` (`runtime/quickjs.rs`);
  - `env!("PIDROID_CODEMODE_PRELUDE")`. `build.rs` copies `runtime-js/dist/codemode-prelude.js` as it does the bundle (`build.rs` L40–61).

- [ ] **Step 1: Write the failing tests** in `tests/codemode_vm.rs`.

  **The fixture.** A helper `run(code, opts) -> Recorded` mirrors upstream's `start()` (`deterministic.test.ts` L56–100):
  - tools `echo` and `wait`;
  - `startedAt = Date.UTC(2026, 0, 15, 10)`, seed 1;
  - every call but `wait` is answered with its args as result `seq`, at `STARTED_AT + 1000 * seq`.

  **Ported cases** (names follow upstream's `it` titles):
  - `same_calls_and_output_for_same_start_seed_results` (L108);
  - `applies_results_in_seq_order` (L159);
  - `fingerprint_before_any_call_and_idle_counts` (L180);
  - `globals_numbered_with_tools_errors_reject` (L209);
  - `clock_monotonic_rejects_non_finite` (L236);
  - `reports_result_processing_at_end` (L249);
  - `unserializable_answer_leaves_call_waiting` (L263);
  - `rejection_carries_properties` (L275);
  - `rejects_bad_properties_and_duplicate_names` (L291);
  - `uses_script_names_the_run_passes` (L312);
  - `abort_is_uncatchable` (L327);
  - `rejects_not_waiting_call_and_reused_seq` (L353).

  **New cases:**
  - `layer_is_timezone_independent`: the test re-runs its own binary with `--exact probe_child` under each `TZ`, and compares stdout. The probe prints:
    - `new Date(2026,0,15,10,0,0).getTime()`;
    - `getHours`, `getDate`, `getDay` and `getTimezoneOffset` around a DST change (`2026-03-08T07:30Z`);
    - `toString()`, `toDateString()`, `toTimeString()`, `toLocaleString()`, `toLocaleDateString()` and `toLocaleTimeString()`;
    - `Date.parse("2026-01-15T10:00")` and `Date.parse("2026-01-15")`;
    - the setters `setHours` and `setDate`.
  - `no_weakref_or_finalization_registry`;
  - `real_date_unreachable` (P4's list);
  - `script_reaches_nothing_but_the_bridge`: `Object.getOwnPropertyNames(globalThis)` equals the prelude's set plus the standard intrinsics; `typeof import` rejects; there is no `__host`, `bridge`, `setTimeout` or `fetch`;
  - `spin_stops_at_budget_deterministically`;
  - `stop_ends_computing_vm_within_50ms`;
  - `heap_bomb_is_out_of_memory`;
  - `deep_recursion_is_range_error`;
  - `measure_polls_per_second` (`#[ignore]`, prints the number).

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test codemode_vm`. Expected: FAIL (`codemode_vm` not found).

- [ ] **Step 3: Implement `spawn_vm` as a port of `vm.js` `startVm`.**
  - **Runtime.** A synchronous `rquickjs::Runtime::new_with_alloc(CappedAllocator{…})`, with `set_max_stack_size(stack_bytes)` and `set_interrupt_handler`. The handler returns true when the stop flag is set, or once polls pass the budget; it records "exhausted" in that case. The context is `Context::custom::<(Date, Eval, RegExpCompiler, RegExp, Json, Proxy, MapSet, TypedArrays, Promise, DOMException)>`: no `WeakRef`, no `Performance`.
  - **Deterministic mode.** First evaluate `codemode_layer.js`. It is a function expression `(startedAt, seed, readNow) => void`. The exact source is the implementer's; the P3/P4 tests are its specification. It does the following:
    - It replaces `globalThis.Date` with a function whose no-argument construction and `now()` read `readNow()`.
    - It maps local-time constructors, getters, setters, `getTimezoneOffset` and the `toString`/`toLocale*` family to their UTC meaning.
    - It treats date-time strings without an offset as UTC in `parse` and construction.
    - It defines `performance = { now: () => readNow() - startedAt }`.
    - It sets `Math.random` to upstream's `prng(seed ^ 0x9e3779b9)` (`vm.js` L56–65) scaled to `[0,1)`.
    - It deletes the real constructor from every reachable path in P4.
    - `readNow` is a native closure over the run's clock: `startedAt`, then each applied result's `now`, `max`'d so it never goes backwards.
  - **Then follow vm.js:**
    - evaluate the prelude with `bridge`, `toolsJson`, `globalsJson` and `storeJson`;
    - post `Started` with `fingerprint(limits)`;
    - evaluate `(async (tools, console) => {<code>\n})` as `codemode.js`;
    - `run`, then `drain`: one `execute_pending_job` at a time, a stop poll every 50 jobs, then `stalled()`;
    - post `Idle{0, issued}`;
    - on the thread loop, `deliver` applies results strictly in `seq` order, buffering early ones, and posts `Idle` after each;
    - report a budget trip as `Crash { message: "Execution exceeded its interrupt budget of <n>" }`; Task 2 maps it to a timeout failure, as `inline.js` L34–46 does.
  - **Prelude source.** `build.mjs` imports `PRELUDE_SOURCE` by file path. The file is not in the package's `exports`, so the build also asserts that `@earendil-works/pi-codemode`'s version is `1.7.0`. It writes the source to `dist/codemode-prelude.js` as plain text.

- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-core --test codemode_vm`, then `cargo test -p pidroid-core --test codemode_vm -- --ignored measure_polls_per_second --nocapture` on the desktop. Expected: PASS, and a polls-per-second figure.

- [ ] **Step 5: Record the spike.** Fill in "Spike record": P1–P5, the prelude and layer hashes, the desktop polls/s and the decision (A′, or stop). Leave `CODEMODE_INTERRUPT_BUDGET` at `100_000` (upstream's default) until Task 8 measures the emulator. Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 6: Commit.** Run `git add core/pidroid-core/src/runtime/codemode_vm.rs core/pidroid-core/src/runtime/codemode_layer.js core/pidroid-core/src/runtime/mod.rs core/pidroid-core/src/runtime/quickjs.rs core/pidroid-core/build.rs core/pidroid-core/tests/codemode_vm.rs runtime-js/build.mjs runtime-js/package.json runtime-js/package-lock.json docs/superpowers/plans/2026-12-02-pidroid-v2-phase2c-codemode.md && git commit -m "feat(codemode): spike: upstream prelude on a native deterministic VM"`.

---

### Task 2: The remote: Rust serve loop, host calls and the `CodemodeRemote` adapter

**Files:**
- Create:
  - `core/pidroid-core/src/codemode.rs`;
  - `core/pidroid-core/tests/codemode_conformance.rs`;
  - `runtime-js/src/builtins/codemode/index.ts` (adapter part only).
- Modify:
  - `core/pidroid-core/src/{agent,lib}.rs`;
  - `runtime-js/src/conformance.ts`.

**Interfaces:**
- **Consumes:** `spawn_vm`, `VmStart`, `VmMessage`, `VmReply` and `VmLimits` (Task 1).
- **Produces:**
  - **Rust.** `pub struct CodemodeHost`, with `CodemodeHost::new(max_vms: usize, limits: VmLimits) -> Arc<Self>` and `host_fns(self: &Arc<Self>) -> HostTable`. The host functions, as JSON in and out:
    - `codemode_execute({ request: CodemodeRemoteRequest })` → `{ run: string }`. It waits for a VM slot up to 60 s. It caps `interruptBudget` and `memoryLimitBytes` at `limits`, as `serveCodemodeRemote` L13–21 does.
    - `codemode_next({ run })` → `{ batch: number, messages: CodemodeRemoteMessage[] } | { end: true }`. These are the batches `serveCodemodeRemote` would pass to `exchange`, in order, buffered and flushed as `remote.js` L56–95 does. A budget trip becomes `{ type: "failure", error: { kind: "timeout", message } }`.
    - `codemode_reply({ run, batch, reply: CodemodeRemoteReply })` → `{}`. `null` means nothing to do, a `result` goes to `VmSession::deliver`, and `stop` ends the run.
    - An unknown run, or a reply that does not parse as `HostToWorkerMessage`, stops the run with `failure` kind `sandbox`. A run ends when its VM is stopped and the terminal batch has been taken. The slot is released when the VM thread exits.
  - **JS** (`builtins/codemode/index.ts`). `export const pidroidRemote: CodemodeRemote` and `export function createSandbox(): RemoteCodemodeSandbox`, which is `new RemoteCodemodeSandbox({ remote: () => pidroidRemote, memoryLimitBytes: CODEMODE_HEAP_BYTES })` from `@earendil-works/pi-codemode/portable`.
    - `pidroidRemote.execute(request, exchange)` calls `codemode_execute`.
    - It then loops on `codemode_next`. For each batch it starts `exchange(messages)` without awaiting it, so concurrent calls give concurrent exchanges as upstream's do. When the exchange settles it sends `codemode_reply`; a rejected exchange sends `{type:"stop"}`.
    - It resolves on `end`.

- [ ] **Step 1: Write the failing tests.**
  - **`tests/codemode_conformance.rs`** boots the conformance bundle and runs `codemodeConformance()` from `src/conformance.ts`. That function holds upstream's `deterministic.test.ts` cases (L108–366) on the `remote` backend, with `createSandbox()` in place of `remote()` (L22–41). It also holds `portable.test.ts` L60–130 (`RemoteCodemodeSandbox`: request plain data, ordered exchanges, limits capped, a remote that returns early gives `kind: "sandbox"`).
  - **Rust unit tests in `codemode.rs`:**
    - `output_flushes_at_1000_items`;
    - `third_execution_waits_for_a_slot`;
    - `admission_times_out_after_60s` (test clock);
    - `bad_reply_stops_run`;
    - `slot_released_when_vm_exits`;
    - `budget_trip_is_timeout_failure`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core codemode`. Expected: FAIL (`codemode_execute` unknown).

- [ ] **Step 3: Implement `CodemodeHost` and `pidroidRemote`.**
  - Each run holds:
    - a `VmSession`;
    - an mpsc queue of batches, fed by the `post` closure, which applies the buffering rules;
    - the slot permit, which moves to the VM thread and is dropped there.
  - Install `host_fns` in `agent.rs` next to the broker's.
  - The conformance bundle needs no new entry: `conformance.ts` imports `createSandbox`.

- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-core codemode`, then `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/codemode.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/lib.rs core/pidroid-core/tests/codemode_conformance.rs runtime-js/src/builtins/codemode/index.ts runtime-js/src/conformance.ts && git commit -m "feat(codemode): RemoteCodemodeSandbox over a native Rust remote"`.

---

### Task 3: The codemode built-in: tool, prompt guideline, default on cloud models

**Files:**
- Create: `runtime-js/src/builtins/codemode/package.json`.
- Modify:
  - `runtime-js/src/builtins/codemode/index.ts`;
  - `runtime-js/src/harness-adapter.ts`;
  - `core/pidroid-core/tests/codemode.rs` (new) and its fixtures under `tests/fixtures/codemode_*.json`.

**Interfaces:**
- **Consumes:** `createSandbox()` (Task 2); `createCodemodeExtension` from `@earendil-works/pi-durable/codemode`; `installBuiltin` and the `DebugTools` extension (`harness-adapter.ts` L1040).
- **Produces:**
  - `export const Codemode: Extension`. It is `createCodemodeExtension({ sandbox, models: false })`, plus a `section("codemode_guideline", () => GUIDELINE)` with the Copy text.
  - `export async function closeCodemode(): Promise<void>`, which is `sandbox.close()`.
  - `harness-adapter.ts` installs `Codemode` with `installBuiltin(registry, "codemode", pkg.version, Codemode)` after `web-fetch` and before `Stamp`. `close` calls `closeCodemode()` before `h.close` (README L467: closing the sandbox is not an outcome).
  - `DebugTools` gains `debug_count {}`. It is test-only (`cfg.debugTools`): it appends a line to `/workspace/debug-count.txt` and returns the line count as text.

- [ ] **Step 1: Write the failing tests** in `tests/codemode.rs`, with `ScriptedServer` fixtures as `tests/approvals.rs` uses them:
  - `script_chains_tools`: the model calls `codemode` with `const a = await tools.ls({path:"/workspace"}); await tools.write({path:"/workspace/b.txt", content: a}); return "ok"`. The result starts `Script completed`, `/workspace/b.txt` exists, and `details.calls` lists `ls` and `write` as `ok`.
  - `prompt_has_codemode_section_and_guideline`: the system prompt sent to the mock contains `<codemode>` and the guideline text.
  - `scripts_cannot_start_scripts`: `tools.codemode` is undefined in a script (`callers: ["model"]`).
  - `output_spill_needs_no_card`: `// @options: {"max_output_tokens": 50}` plus 10 KB of output. The result names a file under `/workspace/.tmp/`, no approval is pending, and `fs:/workspace:write` is allowed by default (spec §7.3 table).
  - `failed_script_keeps_partial_output`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test codemode`. Expected: FAIL (tool `codemode` unavailable).

- [ ] **Step 3: Implement the built-in and its install.** `package.json` follows `web-fetch/package.json`: name `codemode`, version `1.0.0`, and `toolViews: {}` until Task 5.

- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-core --test codemode`, then `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/codemode runtime-js/src/harness-adapter.ts core/pidroid-core/tests/codemode.rs core/pidroid-core/tests/fixtures && git commit -m "feat(codemode): the codemode built-in, default for chaining tools"`.

---

### Task 4: Nested calls ask on the in-chat card (single path)

**Files:**
- Modify:
  - `core/pidroid-core/src/broker/approvals.rs` (`gate`, L168–265: drop `nested` and the branch at L261–266; update the doc comment);
  - `runtime-js/src/approvals.ts` (`gateCall` drops `nested`);
  - `runtime-js/src/builtins/approvals/index.ts`;
  - `runtime-js/src/builtins/web-fetch/index.ts` (no `nested`);
  - `runtime-js/src/ui-feed.ts` (`isParked`);
  - `core/pidroid-core/tests/{broker,approvals,codemode}.rs`.

**Interfaces:**
- **Produces:**
  - `Broker::gate(&self, task_id: &str, tool: &str, reqs: &[CapabilityRequest], agent_says: Option<String>) -> Result<GateVerdict, PolicyError>`. `GateVerdict::Required` now means only the pending cap.
  - `broker_check` args are `{ taskId, tool, requests, agentSays? }`, and a `nested` key is refused as invalid.
  - `gateCall(taskId, tool, requests, agentSays)`.
  - `isParked(live)` adds one case. A `running` tool slot counts as parked when `live.nestedTools` holds at least one unfinished descendant of its task (following `parentTaskId`), and every unfinished descendant is `sleeping` or `waiting`.

- [ ] **Step 1: Write the failing tests.**
  - `tests/broker.rs`:
    - `nested_never_parks` becomes `nested_call_parks_like_any`. The verdict is `Ask`, one pending approval, and no notice.
    - `nested_gate_honours_deny_once` is kept, with the new signature.
  - `tests/approvals.rs`: `broker_check_invalid_and_nested` becomes `broker_check_refuses_nested_key`.
  - `tests/codemode.rs`:
    - `nested_call_parks_on_card_then_runs`: a script calls `write` on `/files/x.md` (`fs:/files:write` asks). `submit` returns `Parked`, and one pending approval exists with the nested task's id. Answering `Allow once` lets the script finish and the file exist.
    - `nested_deny_rejects_in_script`: the script `try { await tools.write(...) } catch (e) { return e.message }` returns text starting `CapabilityDenied: Denied by the user`.
    - `fan_out_nested_calls_each_park`: `Promise.allSettled` over 3 writes to 3 paths gives 3 pending approvals. Answering the second runs only the second.
    - `nested_call_adds_no_notice`.
  - In `runtime-js/test/ui-feed.test.mjs`:
    - `isParked_running_slot_with_sleeping_nested`;
    - `isParked_false_while_a_nested_call_runs`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test broker --test approvals --test codemode` and `cd runtime-js && npm test`. Expected: FAIL (`Required`; `isParked` false).

- [ ] **Step 3: Implement the change.** Remove the parameter end to end. Nothing else in the gate changes: approval ids, leases per (nested) task, the deny answer, the local-network pin and the pending cap all stay. `afterTool` → `broker_task_ended` already runs for nested calls, since hooks see every tool task (cross-check row 2).

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/broker/approvals.rs runtime-js/src/approvals.ts runtime-js/src/builtins/approvals/index.ts runtime-js/src/builtins/web-fetch/index.ts runtime-js/src/ui-feed.ts runtime-js/test/ui-feed.test.mjs core/pidroid-core/tests/broker.rs core/pidroid-core/tests/approvals.rs core/pidroid-core/tests/codemode.rs && git commit -m "feat(approvals): nested tool calls ask on the in-chat card"`.

---

### Task 5: The codemode tool view and nested approvals in the chat

**Files:**
- Modify:
  - `runtime-js/src/ui-feed.ts` (`shapeLive`);
  - `runtime-js/src/builtins/codemode/package.json` (`toolViews.codemode`);
  - `core/pidroid-core/src/ui/api/types.rs` and the feed's parse (`UiSlot.nested_task_ids: Vec<String>`), then the regenerated frb files;
  - `ui/lib/conversation/overlay.dart`;
  - `ui/lib/conversation/tool_view.dart` (icon `'code' => Icons.code`);
  - `ui/test/overlay_test.dart`;
  - `ui/test/tool_view_test.dart`;
  - `core/pidroid-core/tests/tool_views.rs`.

**Interfaces:**
- **Consumes:** Durable's `CodemodeToolDetails` (`{ calls: CodemodeNestedCall[], fullOutputPath? }`) and `LiveState.nestedTools`.
- **Produces:**
  - **Feed slots.** `FeedSlot.nestedTaskIds: string[]` holds every unfinished descendant's task id. A codemode slot whose details are absent gets them **synthesized** from its nested slots: `details = { calls: [{ name, args: <compact JSON cut at 200 chars>, status: "running" | "ok" | "error" }], callSummary }`, which is the final shape, so one view serves both. `callSummary` is `"1 tool call"` or `"<n> tool calls"`.
  - **Done results.** Durable writes `details.calls` without `callSummary`, so `shapeEntry` adds `callSummary` to a codemode result's details.
  - **The view.** `toolViews.codemode`:

    ```json
    { "displayName": "Run script", "icon": "code", "summary": "{details.callSummary}",
      "components": [
        { "id": "root", "component": "List", "children": { "componentId": "call", "path": "/details/calls" } },
        { "id": "call", "component": "Row", "children": ["name", "status"] },
        { "id": "name", "component": "Text", "text": { "@path": "name" } },
        { "id": "status", "component": "Text", "text": { "@path": "status" } } ] }
    ```

  - **Overlay.** `overlay()` attaches a pending approval whose `taskId` is in a slot's `nestedTaskIds` to that slot's row, after its own. A row can now carry several approvals: `ChatRow.approvals: List<UiApproval>` replaces `approval`, and `conversation_page.dart` renders each card in order.

- [ ] **Step 1: Write the failing tests.**
  - `overlay_test.dart`: `nested_approvals_attach_to_codemode_row` (two nested approvals under one slot appear on its row in task order, and none is left to the Inbox).
  - `tool_view_test.dart`: `codemode_view_lists_calls` (the summary reads `2 tool calls`; the rows read `ls ok` and `write running`).
  - `tests/tool_views.rs`: `builtin_codemode_view_valid` (the view parses against the catalog, as for `web_fetch`).
  - `ui-feed.test.mjs`: `codemode_slot_details_synthesized_from_nested`.

- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/overlay_test.dart test/tool_view_test.dart` and `cd runtime-js && npm test`. Expected: FAIL.

- [ ] **Step 3: Implement it.** Regenerate the frb bindings per the 1c rulings.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/src/ui-feed.ts runtime-js/test/ui-feed.test.mjs runtime-js/src/builtins/codemode/package.json core/pidroid-core/src/ui ui/lib/conversation ui/lib/src/rust ui/test/overlay_test.dart ui/test/tool_view_test.dart core/pidroid-core/tests/tool_views.rs core/pidroid-core/src/frb_generated.rs && git commit -m "feat(ui): codemode tool view; nested approvals under the codemode row"`.

---

### Task 6: Entry criterion on the desktop: replay after a kill, responsive agent

**Files:**
- Modify:
  - `core/pidroid-core/tests/codemode.rs`;
  - `core/pidroid-core/src/agent.rs` (`AgentConfig.codemode_budget`, `#[cfg(feature = "test-hooks")]`, passed to `CodemodeHost::new`).

**Interfaces:**
- **Consumes:**
  - `restart(dir, cfg)` and `start` (the `tests/approvals.rs` pattern);
  - `debug_count` (Task 3);
  - nested parking (Task 4).
- **Produces:** the tests below. Nothing new in the product.

- [ ] **Step 1: Write the failing tests.**
  - `kill_while_parked_replays_after_answer`.
    - The script: `const n = await tools.debug_count({}); const w = await tools.write({path:"/files/r.md", content: String(n)}); return [n, Math.random(), Date.now()]`.
    - Drop the agent while `write` is parked.
    - Answer `Allow once` while the agent is stopped (as `answer_while_stopped_delivered_on_boot`), then restart.
    - Expected: the run ends `Script completed`, `/workspace/debug-count.txt` has **1** line, and `/files/r.md` is `1`.
  - `kill_mid_call_does_not_rerun_finished_calls`. Two `debug_count` calls, then a `web_fetch` to a `ScriptedServer` route that stalls. Drop the agent mid-fetch and restart. Expected: the count file has 2 lines and the script completes.
  - `replay_keeps_clock_and_randomness`.
    - The script returns `Math.random()` and `Date.now()` before and after a parked call, then is killed and restarted.
    - Expected: the first-run values, which the test reads from the journal's start (`startedAt`, `seed`) through `debug` inspection, equal the values in the final result. The value after the call equals the journal entry's `at`.
  - `stop_while_nested_parked_ends_vm_and_card`: Stop while parked. The approval is cancelled, no `pidroid-codemode` thread is left after 1 s (the test counts threads by name under `/proc/self/task/*/comm`), and no notice is added.
  - `agent_stays_responsive_while_script_spins`.
    - Conversation A runs `for(;;){}` with `codemode_budget` set so the spin lasts at least 3 s.
    - Meanwhile conversation B's turn (a plain answer) settles, and 20 `App::status()` calls each return within 200 ms.
    - A's result is `Script failed` with `interrupt budget` in its text.
  - `fingerprint_change_refuses_resume`. Kill while parked, then restart with a different `codemode_budget`. The call ends with `The script cannot resume: the sandbox changed since it started` (upstream `codemode.test.ts` L822).

- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test codemode`. Expected: FAIL (`codemode_budget` unknown).

- [ ] **Step 3: Implement the test hook.** Change no product code unless a test shows a defect. Fix any defect in its owning file, with this task's commit.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/agent.rs core/pidroid-core/tests/codemode.rs && git commit -m "test(codemode): replay after a kill, responsive agent (desktop entry criterion)"`.

---

### Task 7: Agent docs and spec text

**Files:**
- Modify:
  - `runtime-js/agent-docs/docs/codemode.md`;
  - `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` (§7.3 step 7, §7.8 table note, §8 "Codemode sandbox");
  - `runtime-js/test/agent-docs.test.mjs` (or the docs test that already checks agent docs; extend it).

**Interfaces:**
- **Consumes:** the caps and copy of this plan.
- **Produces:** the agent doc served at `/resources/docs/codemode.md`.

- [ ] **Step 1: Write the failing test.** `codemode_doc_matches_pidroid`. The doc has no `Phase 2` and no `## Models` heading. It contains the Copy paragraph, `64 MiB` and `At most two codemode scripts run at once`. Its first line is the 1.7.0 attribution.

- [ ] **Step 2: Run it and confirm it fails.** Run `cd runtime-js && npm test`. Expected: FAIL.

- [ ] **Step 3: Edit the doc.**
  - Remove the Phase 2 note and the `models` row of Globals.
  - Remove the `models` mention in the intro sentence and the whole "Models" section.
  - "Call tools" gets the Copy paragraph.
  - Replace "Limits":
    - `A script's VM has 64 MiB of memory.` (then upstream's out-of-memory sentence);
    - `At most two codemode scripts run at once. At capacity, a new script waits for a free one in arrival order; one that gets none within 60 seconds fails without running.`;
    - `A script that computes without calling a tool stops after a fixed amount of work and fails with a timeout.`;
    - keep the last two upstream bullets.
  - Remove the `codemode.mode` settings paragraph (PiDroid has no such setting).
  - Add one line: `Scripts run in UTC: Date shows UTC whatever the phone's time zone.`

  **Spec.**
  - §7.3 step 7's last sentence becomes `Nested calls inside codemode go through steps 1–5 like any call: a capability that asks parks the nested call on its card, and the script waits (owner, 2026-12-02, single path).`
  - §7.8 gains, under the table, `Chosen in plan 2c: A′, the upstream RemoteCodemodeSandbox and prelude on the native sandbox runtime (spike record in the 2c plan).`
  - §8 "Codemode sandbox" is changed to match.

- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add runtime-js/agent-docs/docs/codemode.md runtime-js/test/agent-docs.test.mjs docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "docs(codemode): PiDroid's codemode page; spec §7.3 and §7.8 follow plan 2c"`.

---

### Task 8: Emulator journeys and the entry criterion record

**Files:**
- Modify:
  - `ui/android/app/src/debug/java/app/pidroid/debug/{SelfTest.kt,MockServer.kt}`;
  - `core/pidroid-core/src/jni/debug.rs` (ops `codemodeProbe` and `debugCountValue`);
  - `core/pidroid-core/src/runtime/codemode_vm.rs` (`CODEMODE_INTERRUPT_BUDGET` from the measurement);
  - `ui/integration_test/app_test.dart`;
  - `scripts/emulator-selftest.sh`;
  - `docs/testing/user-journeys.md`;
  - `ui/android/README.md`;
  - this plan ("Spike record", "Entry criterion record").

**Interfaces:**
- **Consumes:** everything above; `kill_resume_via_alarm`'s pending-state pattern (`SelfTest.kt` L617–700).
- **Produces:**
  - **`codemodeProbe`** runs `spawn_vm` directly. It logs `codemode_polls_per_s=<n>` (5 s of `for(;;){}`) and `codemode_roundtrip_ms=<n>` (50 sequential `echo` calls answered in Rust).
  - **`MockServer`** markers:
    - `CODEMODE_KILL_MARKER` answers with a `codemode` call whose script is Task 6's `kill_while_parked_replays_after_answer` script, writing under `/files`;
    - `CODEMODE_SPIN_MARKER` answers with `for(;;){}`.
  - **Self-tests:**
    - `codemode_kill_replay` in suite `lifecycle`, after `kill_resume_via_alarm`. It submits the kill marker, waits for the pending approval, records the state, and kills the process as that test does. On restart it answers `Allow once` with the debug `answer` op. **Pass:** the transcript's codemode result starts `Script completed`, `debugCountValue` is `1`, and it is answered within 90 s of the restart.
    - `codemode_spin_responsive` in suite `core`: submit the spin marker, then measure 20 `Native.status()` calls. **Pass:** each is under 250 ms, and the spin ends within 20 s.
  - **Journeys:**
    - J24, "A codemode script asks on the card": integration test `ui:codemode_card_in_chat`. The mock model calls `codemode` with one `web_fetch` to the mock origin. The card appears under the `Run script` row; tap **Allow this page**. The row then shows `1 tool call` and `web_fetch ok`.
    - J25, "A codemode script survives a kill": native `lifecycle` `codemode_kill_replay`.
  - **README:** Pixel checklist item 37, "Codemode (plan 2c)": `selftest/core` and `selftest/lifecycle` on the Pixel. Read `codemode_polls_per_s` and `codemode_roundtrip_ms`; pass when both codemode tests pass.

- [ ] **Step 1: Write the failing tests:** the two self-tests, J24's integration test, and `debug.rs` `codemode_ops_parse`.

- [ ] **Step 2: Run them and confirm they fail.** Run `scripts/emulator-selftest.sh core`. Expected: FAIL (`unknown op "codemodeProbe"`).

- [ ] **Step 3: Implement it and measure.**
  - Set `CODEMODE_INTERRUPT_BUDGET` to 10 × `codemode_polls_per_s` (emulator), rounded down to 10,000s. The fingerprint changes; nothing stored needs it, since this is pre-release.
  - Add J24 and J25 to `docs/testing/user-journeys.md`, with their rows in the coverage table.
  - Add `codemode_card_in_chat` to the script's `ui` list.

- [ ] **Step 4: Verify.** Run `scripts/emulator-selftest.sh core`, `scripts/emulator-selftest.sh lifecycle` and `scripts/emulator-selftest.sh ui` (run.cloud, API 36, runcloud CLI per `CLAUDE.md`). Expected: `SELFTEST DONE … failed=0` for each. Fill in "Entry criterion record" and the budget in "Spike record". Run `scripts/test.sh`. Expected: PASS.

- [ ] **Step 5: Commit.** Run `git add ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt core/pidroid-core/src/jni/debug.rs core/pidroid-core/src/runtime/codemode_vm.rs ui/integration_test/app_test.dart scripts/emulator-selftest.sh docs/testing/user-journeys.md ui/android/README.md docs/superpowers/plans/2026-12-02-pidroid-v2-phase2c-codemode.md && git commit -m "test(android): codemode journeys and the Phase 2 codemode entry criterion"`.

---

## Spike record

| Criterion | Result | Notes |
|---|---|---|
| P1 prelude unmodified (hash) | — | |
| P2 upstream deterministic cases | — | |
| P3 timezone independence | — | |
| P4 nothing un-virtualized | — | |
| P5 limits; desktop polls/s | — | |
| Emulator polls/s → `CODEMODE_INTERRUPT_BUDGET` | — | Task 8 |
| Decision | — | A′ or stop |

## Entry criterion record

| Criterion (spec §7.8) | Where | Value | Date, device | Commit |
|---|---|---|---|---|
| A codemode script replays correctly after a kill | `lifecycle` `codemode_kill_replay`; desktop `kill_while_parked_replays_after_answer` | — | — | — |
| The agent stays responsive meanwhile | `core` `codemode_spin_responsive`; desktop `agent_stays_responsive_while_script_spins` | — | — | — |
| Same, on the Pixel 10 Pro | Pixel checklist item 37 | owner | owner | — |

## Owner questions

1. **Should extension tools also get a "pause and ask" helper, like `web_fetch`'s redirect hops?**
   - **What this plan already does.** A tool call a codemode script makes asks on the in-chat card and waits. This needs no helper: Pi Durable already runs PiDroid's approval check on these inner calls (cross-check row 2). Extensions that declare their capabilities in their manifest already get the card the same way.
   - **The open case:** an extension that finds out *while running* that it needs something new, such as a URL it only learns from a page. Today such a call fails with "CapabilityRequired", and the agent must ask with `request_grant` and try again.
   - **Recommended: not now.** Keep the failure plus `request_grant` for that rare case. Revisit when an extension that needs it exists.
   - **Alternative:** add a small `pidroid:approvals` helper that lets an extension's tool pause on the card mid-run, as `web_fetch` does for each redirect. Cost: a new extension API that must be documented, mocked for extension tests, and kept stable (about one extra task).
2. **While a script waits for your answer on a card, should PiDroid keep running in the background?**
   - **Recommended: yes, like any running turn.** The existing 60-minute background cap and its **Keep going** notification apply. If Android stops PiDroid anyway, the script resumes where it was once you answer. No new code.
   - **Alternative:** treat a script waiting on a card as fully paused, so Android may stop PiDroid at once to save battery. The script would rely on resuming after a restart every time. Cost: new logic that tells "waiting on you" apart from "working" for scripts, and a risk of pausing real work by mistake.
3. **Which time zone do scripts see?**
   - **Recommended: UTC,** as upstream Pi does. A script that was interrupted resumes correctly even if the phone's time zone changed meanwhile (travel, daylight saving). The cost: a script that works out "today" near midnight may get the UTC date, unless the agent passes the local date in.
   - **Alternative:** the phone's own time zone. Dates in scripts match what you see, but an interrupted script cannot resume if the time zone changed before it restarted; it fails and the agent must run it again.

## Self-review

- **Spec and overview coverage:**

  | Item | Task |
  |---|---|
  | Spike A′ vs B, with deterministic-mode checks (overview §2c; 2a Owner answer 5) | 1 |
  | Script VM on its own thread, tool calls relayed, agent responsive (§7.8) | 1, 2, 6 |
  | Upstream journal, fingerprint and replay, unmodified (§7.8 A, overview A′) | 2, 3, 6 |
  | Entry criterion: replays after a kill while the agent stays responsive (§7.8) | 6 (desktop), 8 (emulator, Pixel) |
  | Nested calls and approvals: single path (owner 2026-12-02; supersedes §7.3 step 7) | 4, 7 |
  | Codemode tool view | 5 |
  | Codemode the default for chaining tools on cloud models (§7.8) | 3 |
  | `docs/codemode.md` loses its Phase 2 note | 7 |
  | Unit, integration, emulator journeys | 1, 2, 4–6 (unit/integration), 8 (J24, J25) |

- **Type consistency:**
  - `VmStart`/`VmMessage`/`VmReply`/`VmLimits`/`spawn_vm` (Task 1) are used by `CodemodeHost` (Task 2) and `codemodeProbe` (Task 8).
  - `createSandbox`/`pidroidRemote` (Task 2) are used by `Codemode` (Task 3) and `conformance.ts`.
  - `Broker::gate` without `nested` and `gateCall` (Task 4) are used by the approvals built-in and `web_fetch`.
  - `isParked` (Task 4) and `FeedSlot.nestedTaskIds`/`UiSlot.nested_task_ids`/`ChatRow.approvals` (Task 5) are used by the overlay.
  - `debug_count` (Task 3) is used in Tasks 6 and 8.
  - `codemode_budget` (Task 6) is test-hooks only.
- **Review Focus:** each item has its test in its owning task (Tasks 1, 4, 5, 6).
- **Proportion:** signatures, values, copy and test names. The only code is the tool view JSON, which is exact data.
